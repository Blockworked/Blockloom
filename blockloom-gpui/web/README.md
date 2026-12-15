# Blockloom browser editor

This workspace builds the GPUI Code view for a browser. Keep Blockloom,
blockstitch and blockworked.com beside one another. The browser and native
workspaces have separate manifests and lockfiles. The build script reads the
unpublished Blockstitch revision from the sibling Git checkout. Publish that
commit before building from a standalone checkout or in CI.

From this directory, with Rust 1.100, wasm-bindgen-cli 0.2.128 and gzip:

```sh
rustup target add wasm32-unknown-unknown
./build.sh
cd ../../../blockworked.com/apps/loom
npm ci
npm run dev
```

Open http://127.0.0.1:8796. Drag WHEN STARTED onto the canvas. In Motion,
drag move steps under it, then double-click the number. Switch between
Player and Ground, undo or redo, reload, or download the embedded
`.blockloom` export. This preview uses one 2D starter project per browser
origin. Clearing site data removes it. Downloads contain the project in
the same format as `blockloom_core::project::export_project`. They exclude
external assets. History is in memory and resets on reload.

## What runs

- `../src/web.rs` is a host for the native `actor`, `palette` and `edits`
  modules and their real Blockstitch GPUI editor, controls, fonts and events.
  The native desktop executable remains independent.
- `src/backend.rs` uses Blockloom's Project, FrontendView, wire codec and
  typed graph operations. As on desktop, the graph and GPUI depend on
  different Blockstitch commits. Keep `document-core` at the root project's
  pin. The canvas crosses that boundary as wire JSON.
- Standalone [GPUI at 531fd5d](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs)
  exposes `web_init` and `single_threaded_web`. Disable the default
  multithreaded feature throughout the dependency graph for stable Rust.
  [The backend](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_web/src/platform.rs)
  tries WebGPU before WebGL2. Upstream still exposed the same entry points at
  [2a7091b](https://github.com/zed-industries/gpui/blob/2a7091bc5a639d0160bac2f48595009d9dbdab42/crates/gpui_platform/src/gpui_platform.rs).
  Only the pin was compiled. Browser clocks, platform-specific primary
  selection and missing system fonts needed fixes in Blockstitch.

## Toward the complete editor

1. Move the pure parts of the desktop dispatch handlers into a shared
   engine module. Test the same recorded commands through both hosts.
   Cover invalid numeric buffers, coalesced undo, clipboard, variables,
   collections, custom definitions and reporter branches. The web host
   currently supports ordinary stacks, values, notes and actor selection.
2. Share the actor panel, inspector, project library, dialogs and shortcuts.
   Replace filesystem, thread, native menu and process dependencies with
   host services. Replace synchronous whole-document localStorage writes
   and snapshot history with IndexedDB revisions, transactional conflict
   checks and asset storage before accepting large or multiple projects.
   The current stale-tab check cannot serialize simultaneous writers.
3. Add isolated Play via `blockloom-runtime/src/web.rs::start_game`.
   It accepts a GamePack and in-memory files. The editor's native
   runtime sockets, Vulkan buffer imports and MJPEG path cannot run in
   the browser. Start with reviewed VM-only projects. Follow the host's
   isolation design before handling third-party content.
4. Test on additional browsers, input methods, touch and narrow screens.
   This first pass targets a desktop-sized Chromium viewport. Profile the
   WebGPU surface format warning and cold startup before release.

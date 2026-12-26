# Blockloom browser editor

This workspace builds the GPUI editor for a browser. Keep Blockloom and
blockworked.com beside one another. The native and browser workspaces
pin the same Blockstitch revision in separate manifests and lockfiles.

From this directory, with Rust 1.100, wasm-bindgen-cli 0.2.128, Git, GNU sed, patch, flock and gzip:

```sh
rustup target add wasm32-unknown-unknown
./build.sh
cd ../../../blockworked.com/apps/loom
npm ci
npm run build:3d
npm run dev
```

Open http://127.0.0.1:8796. Drag WHEN STARTED onto the canvas. In Motion,
drag move steps under it, then double-click the number. In Custom, choose
Make a Block, type a name, add an input and press OK. Drag a call from
My blocks. Right-click its header to edit the definition. Switch between
Player and Ground, undo or redo, reload, or download the embedded
`.blockloom` export. Studio stores separate 2D and 3D drafts per browser
origin. Open `/studio?mode=3d` for the 3D starter. Clearing site data removes
both drafts. Downloads contain the project in
the same format as `blockloom_core::project::export_project`. They exclude
external assets. History is in memory and resets on reload.

Code and Game open together. Drag the divider to resize them, choose a tab
to expand it or select Split to restore both. Actor selection, canvas edits,
transforms and interface edits go through the same in-memory Session and
undo history. A standalone Code host remains at `/code` for regression tests.
Account drafts stay in the studio until the user saves them.

[Sound in Loom](../../docs/audio-browser.md) covers spatial voice limits,
the versioned Web Audio snapshot and how to test both ends together.

## Co-editing module

`build.sh` also stages `blockloom_collab.{js,bin}` and the editor's
`snippets/` folder. The module, built from `collab/`, holds Loro and is
fetched only when someone shares or joins (`src/coedit.rs`), so the editor's
own download doesn't grow. Studio's **Share** in `blockworked.com/apps/loom`
(`public/sharing.js`, relay in `src/edit-rooms.js`) owns the socket and calls
the exports in `src/sharing.rs`: `shareProject`, `joinProject`,
`receiveEdits`, `shareSnapshot` and `stopSharing`. Each local edit leaves
through `sendEdits` in `browser.js`. While sharing, Undo and Redo step only
this editor's own edits, and a teammate's edits replace local history.

## Connected agents (local experiment)

Rebuild the editor and use the sibling Loom Worker with its local agent
migrations. From `blockworked.com/apps/loom`, run
`LOOM_CONNECTED_AGENTS=1 node scripts/agent-demo.mjs` for a disposable
Platformer account. The default Worker has no agent controls. Grant access
only to the local test client you started. In Studio, open **Connected agents**
in the header to review proposals or revoke access.

A private review link opens a single-scene 2D collectible proposal. Press
Right in the preview to collect the sample coin. The sandboxed player runs
a copy. **Apply to editor** checks the grant and saved revision again and
commits the reviewed copy to the GPUI session as one edit. Undo and Redo
stay local. Use **Save** explicitly to update the account.

For an isolated build that preserves an existing browser bundle, from this
web directory run:

```sh
bundle=$(mktemp -d)
cp ../../../blockworked.com/apps/loom/public/browser.js "$bundle/"
LOOM_PUBLIC_DIR="$bundle" ./build.sh
cd ../../../blockworked.com/apps/loom
LOOM_TEST_WEB_DIR="$bundle" node --test test-browser/agents.test.js
```

## What runs

- `../src/web.rs` is a host for the native `actor`, `palette`, `dialogs` and `edits`
  modules and their real Blockstitch GPUI editor, controls, fonts and events.
  The native desktop executable remains independent.
- `src/studio.rs` shares the desktop actor tree, inspector, dialogs,
  Interface designer and icon set. The browser hosts the tabs, GPU surface,
  appearance fields and device preview. The code frame stays mounted when
  the editor switches views. Native device tools remain desktop-only.
- `src/backend.rs` uses Blockloom's Project, wire codec and
  typed graph operations. As on desktop, the graph and GPUI depend on
  different Blockstitch commits. Keep `document-core` at the root project's
  pin. Only the selected actor and shared collections cross that boundary
  as wire JSON. Saves still include the entire project.
- `src/preview.rs` hosts the real block VM with keyboard events, motion,
  dialogue and 2D platform physics at a fixed 60 Hz. For 3D,
  `src/physics.rs` steps Rapier with metre-scale primitives, collision
  filters, triggers and block-driven forces. The website renders either
  scene type with WebGPU or WebGL2. Stop discards simulation state.
- `src/flipbook.rs` runs sprite sheets through the native animation cursor
  and state machine. Frames carry clip and frame indices, plus the outgoing
  indices and opacity during crossfades. The host retains image pixels,
  sheet metadata and thumbnails.
- `src/scenes.rs` applies scene edits through the project session. Up to
  16 scenes share one dimension. The browser player boots the default
  scene. The host keeps static grids and embedded geometry between frames.
- `src/tilemap.rs` uses native brushes, autotile rules and tile sensors for
  2D maps. Each scene supports 4,096 cells across its maps and up to 1,024
  tiles per sheet. **Paint tile** changes the running copy. **Tile at**
  reads the new cell next tick, including on rotated and scaled maps.
  The browser sweeps dynamic actors' axis-aligned boxes against merged
  solid tiles, skipping passable cells. Spawn, checkpoint, kill, water and
  ladder regions use the same priority and inset bounds as desktop.
- `src/terrain.rs` uses the shared sculpt operations and stores 129 by 129
  grids inline. Desktop reads them through the core terrain store. Terrain
  collisions use the same heights and holes as the web renderer.
- `src/surface.rs` applies camera, lighting, material, exposure and fog
  blocks. The site validates embedded mesh data and bounded shader graphs.
  Ray tracing and GI blocks update scene lighting. The host reports the
  current WebGPU tracing capability to each VM independently.
- `src/controller.rs` uses the core character controller and motor services.
  `src/joints.rs` applies native constraint plans to Rapier bodies. Each
  preview owns its own controller, motor and joint state.
- `src/plugins.rs` calls the Voxel and Palette crates through their
  `embedded` features. Include the sibling SDK and workspace plugin
  sources when building. Dynamic plugin libraries, external assets and
  streaming voxel worlds remain desktop features.
- Standalone [GPUI at 531fd5d](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs)
  exposes `web_init` and `single_threaded_web`. Disable the default
  multithreaded feature throughout the dependency graph for stable Rust.
  [The backend](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_web/src/platform.rs)
  tries WebGPU before WebGL2. Upstream still exposed the same entry points at
  [2a7091b](https://github.com/zed-industries/gpui/blob/2a7091bc5a639d0160bac2f48595009d9dbdab42/crates/gpui_platform/src/gpui_platform.rs).
  Only the pin was compiled. Browser clocks, platform-specific primary
  selection and missing system fonts needed fixes in Blockstitch.

## Sprite animation

Apply an image to a 2D actor and add clips in Appearance. Each clip can use
a different range and grid on that image. With no states, the first clip
plays automatically. With states, playback starts in the initial state or
waits for a **play animation** block if that field is empty. The block looks
up a state first, then a state using the named clip, then a standalone clip.

Add transitions in priority order. Each 60 Hz tick takes the first matching
clip end, marker, trigger or variable comparison. **Fire animation trigger**
lasts one tick. **After clip ends** is the fallback for a Once clip. A blank
transition blend uses the animation's crossfade. Root motion moves the
actor by the clip's local X and Y distances per pass, scaled and rotated
with the actor. Marker and end hats still fire when a transition is taken.
The reporters read the active clip, its one-based frame and whether it plays.

The web editor supports 16 clips and 16 states per actor, 16 transitions
per state and 128 frames per clip. Rig animation, blend spaces and skeletal
layers remain desktop features. After building, run
`node --test test/animations-vm.test.js test/assets.test.js` from
`blockworked.com/apps/loom` to check the VM against saved project data.

## Multiplayer

Under Events, find Multiplayer. To move a second actor, make a WHEN STARTED
stack with a forever loop. Inside it, put an if with **player [2] [right
arrow] down?** as its condition and change X by 4 in its body. Change the
player number to 1 to use the host's keys. Use WHEN PLAYER [2] JOINS and
WHEN PLAYER [2] LEAVES to show and hide the guest actor.

`Preview.stepRoom(seconds, keysJson, seatsJson)` requires multiplayer
enabled. The host is player 1. Each entry in the guest array stands for
one player from 2 through 8. An empty array means connected with no keys,
and null means disconnected. Keep gaps when a player leaves. Keys can be
ArrowLeft, ArrowRight, ArrowUp, ArrowDown and Space. Older projects with
the native default of eight guests have one web guest. New web projects
store the chosen number of guests from one to seven.
The older `stepOnline` method accepts a single guest. The regular `step`
method runs solo. The preview never opens a socket.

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
   Cover invalid numeric buffers, coalesced undo, clipboard and collection
   contents. The web host handles ordinary stacks, reporter branches,
   values, notes, actor selection, data creation and custom definitions.
2. Share the project library and shortcuts. Extend the inspector to physics.
   Replace filesystem, thread, native menu and process dependencies with
   host services. Replace synchronous whole-document localStorage writes
   and snapshot history with IndexedDB revisions, transactional conflict
   checks and asset storage before accepting large or multiple projects.
   The current stale-tab check cannot serialize simultaneous writers.
3. Compare the browser VM against desktop behavior. Extend physics,
   scene transitions and rendering through the full runtime's in-memory
   GamePack path. Preserve isolation of reviewed community projects.
   The desktop runtime's sockets, Vulkan imports and MJPEG are native only.
4. Test on additional browsers, input methods, touch and narrow screens.
   This first pass targets a desktop-sized Chromium viewport. Profile cold
   startup and high-DPI presentation on more devices before release.

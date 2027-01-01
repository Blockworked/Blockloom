# Building and shipping

Desktop builds, the web player, on-screen touch controls and Android devices. Split out of `CLAUDE.md`; the index there lists every page.

## Building a game

An adapter can request a [project asset check](plugins.md) at build
admission. Blockloom runs it in the matching trusted native player before
writing an export. For a cross-build the check receives the destination
triple. Execution and rendering on that destination still need separate
verification.

Desktop projects with engine plugins build on the destination OS and
architecture. To ship VOXEL on Windows x64, open the same project with
its lockfile in the matching Windows x64 editor and build there. A
different desktop target fails before packaging. The generic player
lacks the native modules declared by the project. The engine generator
escapes patch paths for TOML so Windows separators survive in both
the player manifest and the plugin author’s Cargo configuration.

The optional Windows VOXEL check in Build artifacts stages a sealed
adapter and player on a native x64 runner. It runs
[`desktop_smoke.py`](../../plugins/voxel/samples/signed-dock/desktop_smoke.py)
twice. The first pass uses two loopback hosts in sequence. The second
uses the shell's Play command with a software graphics adapter, then
the exported host. Both check the saved bodies, joints, floor, seat,
changed stop and new lease in a separate process. The script keeps
the compiler and engine checkout out of the project build. The check
does not publish a package. It verifies the installed player's full digest
against the receipt. The Windows export carries a different icon, so the
check compares its entry point and executable sections with the installed
player and looks for each image from the exported ICO in its resources.

For Android, the native host checks the adapter's assets for the target.
Build then compiles the approved plugins into a library for each ABI.
The full editor includes the engine sources and vendored crates for
offline builds. An installation with only a prelinked desktop player
needs the full kit or a matching checkout in `BLOCKLOOM_ENGINE_SOURCE`.
Build checks for these files before creating a debug key or an APK.
See [Build a custom player](../android-play.md#build-a-custom-player).

Build is not Export. Export writes a `.blockloom` file for somebody else's
editor; Build makes a runnable folder and a ZIP somebody can share without
Blockloom at all. Windows keeps the player and `game/` together. Linux adds a
portable shell launcher, a `.desktop` entry and a PNG icon. macOS uses the
native bundle layout:

```text
Pond Game/
  Pond Game.exe        the player: `blockloom-runtime`, renamed
  Pond Game.ico        the project icon, also embedded in the executable
  game/
    game.pack          the document, and the format version it was written at
    assets/...         the project's assets, minus the script sources
    .blockloom/atlas.* the Image looks baked into one sprite sheet
    .blockloom/build/  native blocks and script libraries; game systems'
                       wasm modules under wasm32-unknown-unknown/
```

```text
Pond Game.app/
  Contents/
    Info.plist
    MacOS/Pond Game
    Resources/
      GameIcon.icns
      game/...
```

`blockloom-core/src/build.rs` lays that out and `commands::build_game` drives
it. The player finds `game/game.pack` beside its own executable, or under the
app's `Contents/Resources` on macOS. That `game/` is handed to the runtime as
the project folder, which is why assets and native libraries keep the spelling
they have inside a project.

The pack uses the oldest version that can run it. A plain game uses 1,
plugins need 2, enabled game systems need 3, and in-game Workbench or an
`EncounterZone` needs 4. Native multiplayer packs use 5 and carry a content
hash. Living worlds require 6. A continuous portal in any scene requires 7.
Authored curtains require 8, including in games with portals. Older players
refuse these packs before they can ignore physics components.

The [arena profiles](../multiplayer-arenas.md) only play from a saved
project. The build target checks and game pack reader both reject an
arena. Its two native clients require their own matching player build
and a host-issued seat invite. Ordinary multiplayer stays on pack 5
unless another feature raises the required version.

`GamePack::from_json` checks the version header before reading the project.
For versions 7 and 8 it checks both rooms, the opening and the rotation
and motion settings before normalizing the document. Version 8 also
checks the grid, material, attachment targets and scale. A pack carries
the rest recipe. Particle positions, velocities, collision meshes and
Rapier handles are local to the running game. Each 3D scene can have one
two-way link, authored on one room. Play and Build check all scenes,
including those reached by a scene switch. Continuous portals and curtains require
single-player desktop play with VR off. Build checks the target before
replacing a previous export. The editable Loom copy and the LAN guest
preview also reject these projects. Headless playmode tests check the
same room and link settings before the first tick.

A player built without the `workbench` Cargo feature refuses any pack that
requires Workbench support. Desktop builds can ship Workbench enabled or sealed
(`seal_workbench`). Web and Android exports require Workbench to be sealed.
Desktop, web and Android builds include enabled game systems.

Project Settings holds one image asset for build branding. Packaging converts
it into a multi-size Windows ICO, a macOS ICNS and a Linux PNG; an empty setting
uses Blockloom's bundled icon. The ZIP contains the platform-named build folder
as its top-level entry and preserves executable bits for Linux and macOS.

`player::Launch` is the one fork: a pack beside the binary means player mode,
which takes its dimension from the document rather than `--mode`, presses its
own green flag, never reads stdin, reports nothing (`bridge::attached` is
false, so the status corner and the editor handshake are skipped), and exits
when the world stops, since nothing can press Play again - `stop all` is how a
built game quits. `--play <folder>` runs a build without renaming anything.

A build always ships the document so the VM remains a fallback. With "Compile
blocks for maximum speed" enabled, it also ships one optimized native logic
library and the player schedules that instead. The option defaults on when the
project and target toolchain support it. Scripts ship as the libraries the
editor already compiled, and one that won't compile fails the build rather
than shipping an actor that quietly does nothing.

Which platforms an install can build for is a question about what it has. The
machine doing the building always has a player, since the runtime the editor
plays with is one. `just player` stages an optimized one for this machine under
`players/<triple>/` next to the editor (the `dist` profile: fat LTO, one
codegen unit, stripped, while `just build` keeps the release profile's quicker
link for the edit-run loop), and `just stage-player <triple> <file>` takes one
built elsewhere. Host exports use the newer of the staged player and that
runtime, so a stale staged copy cannot undo a recent editor/runtime fix.
Another desktop's player comes with its [export platform](#building-for-another-desktop).

Scripts are native too, so `script::compile_for` cross-builds them into
`.blockloom/build/<triple>/`, leaving Play's own build where the runtime has
always looked for it. `build::targets` answers for the player and the scripts
at once, which is what the Build dialog lists, with the reason attached to
every platform it can't offer. A guest-language script is one wasm module
whatever the platform, so a build copies it into `.blockloom/build/guest/`
rather than cross-building anything; a `.wasm` script ships inside `assets/`,
where the runtime loads it from. Android loads Rust actor
libraries beside the player and core modules from APK assets. The Android
exporter checks each sandbox module against the host ABI before signing.
Both ABIs share the same C, prebuilt and Rust system modules.

A build folder is named for the project and the platform - `Pond Game (Linux
x64)` - because one output folder holds a build per platform, and three folders
called the same thing would be three chances to ship the wrong one.

## Offline checkpoint builds

A room uses its own pack version 12. Existing packs keep their versions.
The desktop builder only admits the host target, without dedicated mode,
native block compilation, project plugins or streamed scenes. It lowers
the input script into checked bindings. Builds include the room recipe
and assets built into the player. No player history or loose project files
are copied. Archive reading and observation import stay off in the build
unless the creator separately allows the archive in builds.

An authored 2D scene with observation import disabled replaces the three
recorded-reply arguments with their fingerprint. The reader rejects a
denied pack that still contains a full reply. The fingerprint keeps the
same family address across permission changes. A newly restricted build
can reopen a head that selected a reply earlier without displaying the
choice, answer or source. An already distributed offline player keeps
its own grants.

The editor pins the checked controls, grants, PID, project revision and
editor session when queuing a build. A missing or replaced editor lock
invalidates the request. A standalone build needs an unowned project.
The builder stages a new folder, runs that player with `--checkpoint-check`
on that exact pack in an empty profile and verifies its version and file
digest. It rechecks the saved project, lowered bindings, ownership and
revision before renaming the generation containing the folder and ZIP.
A failed build leaves prior generations alone. The receipt qualifies
pack recognition on the local desktop. Run a real Play and reopen test
separately. Web, Android, server and foreign desktop targets are refused.

## Building for another desktop

Windows, Linux and macOS games can each be built from any of the three. What
that takes is an export platform (`blockloom_core::export`), a folder each
release publishes per desktop:

```text
export.json          the Blockloom, rustc and formats it was made for
player/              that desktop's player
sysroot/             Rust's standard library for it
  .../self-contained/  what stands in for its system libraries
engine/<host>/       optional: the compiled engine, for engine plugins
licenses/
```

They are a download of their own, made once per Blockloom version and shared by
every project, in `export-platforms/<version>/` under the Hub's folder. The
Build dialog offers **Download and build** for a desktop that isn't here yet,
the Hub lists them on an installation's page under Export platforms, and
`list-export-platforms`, `add-export-platform platform=<triple>` and
`remove-export-platform` do the same from the shell or MCP
(`build-game addPlatform=true` downloads first when it has to). `hubctl` has
the same three commands. Uninstalling the last editor of a version removes that
version's platforms. `BLOCKLOOM_EXPORT_PLATFORMS` names a folder of them to use
instead. A platform for another Blockloom version or another rustc is refused
with what to do about it.

Scripts and compiled blocks link with the linker rustc ships (`rust-lld`), so no
compiler, SDK or C library has to be installed on either side:

- **Windows** libraries use Rust's `x86_64-pc-windows-gnullvm` target, whose
  runtime files Rust itself publishes (`rust-mingw`). The player is still the
  MSVC build. The two meet only across the C interface in `script::abi`, which
  is the same for both. Microsoft's own libraries can't be passed on, so
  `-msvc` is never linked away from Windows. The game's icon and version are
  written into the player's resources by `blockloom-core/src/pe.rs`.
- **Linux** and **macOS** system libraries are stood in for by files with only
  names in them (`scripts/link_stubs.py`): shared objects with glibc's symbols
  and versions, and text stubs listing what Rust's standard library calls. No
  glibc and no Apple SDK is shipped. The linker signs Mac libraries ad hoc,
  which Apple silicon requires.

A Mac game built on another system isn't signed with a Developer ID or
notarized, since both need a Mac and an Apple account, so a player who downloads
it has to allow it in System Settings once. Sign it on a Mac before selling it.

Engine plugins are linked into the player itself, so they also need that
desktop's compiled engine, a second and larger download (`engine/<host>/`, one
per kind of computer that links it, because it holds Rust's compiler plugins). It is
an [engine kit](plugins.md) without the sources, and its player is a
`gnullvm` program on Windows. There is none for macOS: linking the engine needs
Apple's SDK, which its license allows only on Apple computers, so a project
with engine plugins is built for macOS on a Mac.

`scripts/export-platform.py pack` (`just export-platform`) makes this machine's
platform, which `package-release.py` runs for each desktop. `export-platform.py
engine <platform ZIP>` (`just export-engine`) makes the engine for another
desktop on this one, compiling its C and C++ parts with Zig's clang
(`scripts/cross_tools.py`). The release catalog lists both under `platforms`,
an engine with the `host` it runs on. To try them from a source checkout, run
`add-export-platform file=<the ZIP>`.

## Releasing Blockloom

A version tag matching `Cargo.toml` runs `release.yml`: `build-packages.yml`
builds each desktop's editor, Hub and players. Each desktop package waits
for its own editor and native player plus the shared Android and web players.
If a runner is unavailable, the other platforms can still produce test kits.
Publishing waits for all packages. `package-release.py` zips the GPUI editor
(with the pinned Rust toolchain and the engine kit), the Hub and that
desktop's export platform, then the `engines` job links each export
platform's engine on every other desktop. They write `catalog-<target>.json`
files beside them for the Hub's release list and update check. Signing happens
only for a tag, and only with these repository secrets; without them macOS is
signed ad hoc and Windows not at all:

- macOS: `BLOCKLOOM_MACOS_CERT` (a base64 Developer ID Application `.p12`),
  `BLOCKLOOM_MACOS_CERT_PASSWORD` and `BLOCKLOOM_MACOS_SIGN_IDENTITY` sign
  every Mach-O under the hardened runtime with
  `scripts/macos-entitlements.plist` (JIT, and unsigned libraries for the
  scripts and engine plugins the editor builds locally). With
  `BLOCKLOOM_NOTARY_KEY` (an App Store Connect `.p8`), `_KEY_ID` and
  `_ISSUER` both zips also go through `notarytool`; a zip can't be stapled,
  so Gatekeeper checks online.
- Windows: `BLOCKLOOM_WINDOWS_CERT` (a base64 `.pfx`) and
  `BLOCKLOOM_WINDOWS_CERT_PASSWORD` Authenticode-sign every `.exe` and
  `.dll` outside the bundled toolchain with `signtool`, timestamped.

Component jobs transfer binaries and players to a clean packaging checkout.
The editor, Android players and packaging tools use the same triggering
commit, or the requested release tag, even if the branch advances.
Before creating the engine kit, `package-release.py` prepares the pinned
patches in that checkout so Cargo can vendor the staged engine sources.
On Windows, set `RUNNER_TEMP` to a short writable path for local packaging.
The packaging job uses the runner's short scratch directory to leave space
for long Rust object names. Kit builds pass ordinary drive paths to Cargo
where possible so MSBuild can run commands in the output directory.
Installed kits pass dependency paths to rustc in a temporary argument
file and use the local linker.
The packager clamps file timestamps to the ZIP date range so bundled tools
with dates before 1980 can ship without changing the source files.
When the editor ZIP reaches [GitHub's 2 GiB asset limit](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases),
the packager splits it after signing and notarization. Each numbered file
(`.zip.001`, `.zip.002` and so on) has its own size and SHA-256 in the
catalog's `parts` list. Use the Hub from the same release or newer. It checks
each part and then the complete ZIP before extracting. For a manual install,
download every part to one folder, concatenate them in numeric order and
check the resulting ZIP against the top-level size and SHA-256 for that target.
Smaller releases still ship as one ZIP.

The kit also links the release's VOXEL package into one host player.
Capture enables `blockloom-engine/stock-voxel` so the prebuilt Worldgen
library includes `fit` for VOXEL's reference tools. The installed linker
uses rustc directly and cannot add dependency features at link time.
`project_runtime::stock` stages the package, license and engine source
with the same seal as `just voxel-plugin`. It puts the player and
`player.json` in `engine/stock/<set>/`. After native deployment and
signing, `finish_players` records the final executable digest before
archiving. The catalog hash covers the receipt and executable together.
The release should publish exactly the matching sealed adapter.
On Windows the editor and Hub each link their own icon and version directly
into the executable. The shared GPUI library carries neither resource.

The installed linker enables each plugin's default features and their local
dependencies. Features that require a different set of dependency artifacts
need a source build. To check the packaged kit against the stock VOXEL adapter,
set `BLOCKLOOM_ENGINE_KIT` to its extracted `engine` directory and run
`cargo test -p blockloom-app --lib packaged_kit_links_stock_voxel -- --ignored`.

Linux builds aren't signed; the catalog's SHA-256 is what the Hub checks.

### Loom Canary registration

The Linux, macOS and Windows editors ship one Linux-built Web player and
each includes the Rust `wasm32-unknown-unknown` standard library. For a tag,
the Linux packaging job runs its release shell on a new empty project.
The pinned Loom staging tool combines the tagged loader with the reviewed
site bridge. Update the site revision in `build-platform.yml` when the bridge
changes. The `loom-engine` artifact contains just the pack and launcher.

Before the first release, configure the `loom-canary` GitHub environment.
Limit access to trusted release refs and review manual dispatches. Set
`LOOM_ACCOUNT_ID` as an environment variable and store `LOOM_R2_ACCESS_KEY_ID`
and `LOOM_R2_SECRET_ACCESS_KEY` as environment secrets. Use a dedicated Object
Read & Write credential scoped to the `blockloom-projects-canary` bucket.
That bucket also contains private games. Keep the credential out of build jobs.

After catalog verification, Release compares the pack with the WebAssembly
and JS in all three ZIPs and checks for Web Rust libraries. It creates missing
objects under `engines/`, then verifies the player bytes, frame and nonce at
`https://loom.canary.blockworked.com`. A failed check stops publication.
Reruns reuse identical objects and can complete a partial upload. Different
bytes at an existing key stop the release. Review launcher-only changes for
the effect on games that already use that player before updating the frame
manually. After verification the job switches `engines/current.json` to the
verified filename and byte count and checks the public response. All starter
games use this selection. Published builds still name their own pack.

For a read-only check, extract the trusted workflow's `loom-engine` artifact
into `loom-stage/engines`. The second command needs the combined catalog and
editor archives in `artifacts`. The third checks the live Canary endpoints.

```sh
python scripts/test-loom-engine.py
python scripts/loom-engine.py check loom-stage --packages artifacts
python scripts/loom-engine.py verify loom-stage
```

## The web player

By default the Web target (`wasm32-unknown-unknown`) makes one `.html` holding
everything: `build::build_web` lays the game folder out as a native build
does, then `web_build::page` gzips the staged player (the wasm and its wasm-bindgen glue
under `players/wasm32-unknown-unknown/`, which `just web-player` stages), the
pack, every game file and each script's wasm module
into one archive, base64'd into the page. The page unpacks it with
`DecompressionStream`, imports the glue from a blob URL, compiles the script
modules and, on a click (audio needs the gesture), calls `web::start_game`.
So it opens from disk as well as any static host. Always SDR, always the VM.

The game runs on an integrated server there too, in a Web Worker
(`web_server.rs`). The page compiles the player's wasm once, starts a
classic worker from a blob of `player-worker.js` plus the page's `WORKER`
script and posts it the module, the game files and the script modules. A
page opened from disk can't import a module into a worker, so the build
ships that copy of the glue as a classic script (`web_build::classic_glue`,
its exports on `self.blockloomPlayer`) and refuses a glue that imports JS
snippets; `start_game` gets the
worker and the drawing world follows it through `WorkerServer`, posting a
`start` (mode, rate and the page's `blockloom-` localStorage entries), its
editor messages and each frame's `ClientInput` as JSON. The worker builds a
`JsonServer` on the same mounted files, steps it on a timer paced to the
fixed rate (dropping a debt over ten ticks) and posts each `ServerTick` back.
A worker has no localStorage: its saves read the copy it was given and post
each write to the page, which keeps it. A worker error or panic reaches the
page's overlay, and a browser that can't start the worker plays on the page
as before (`integrated()` is whether there is a worker). `just web-smoke`
fails unless the worker is running (`--direct` expects none). The server
samples its own actors and level before running blocks. Sending those in
client input would also send the infinite depth of flat rooms as JSON null.
Run `just web-smoke <page> --doorways` on either the 2D or 3D Doorways
sample. It checks two round trips, following the same crate past the middle
of each track and checking that both paddles return home. In the 3D sample
it also switches the Camera actor between the hall, shaft and overview.
The smoke test runs headless by default. If the Vulkan driver needs a
display surface, add `--headed`. On Linux, use
`xvfb-run -a just web-smoke <page> --doorways --headed` for a private display.

Engine plugins can also submit independent jobs to `blockloom_engine::compute`
on Wasm. The Web template creates up to four classic workers on demand, leaving
two logical CPUs for the page and simulation. Browsers reporting 4 GiB of
memory or less get at most two workers. Each instantiates the compiled
player module and links the engine modules without building an App. Workers
have separate memories and receive no game files or saves. The page sends a
configuration on first use or replacement and transfers each job's input and
output buffers. No shared memory or extra hosting headers are required.

Register a named kernel from the module's `link` hook. Call `configure` on the
page before submitting jobs. Check `capacity` for local fallback and retry a
busy pool next frame. Poll the ticket for a result or drop it to discard late
work. A startup failure, worker error or 30 second timeout stops the pool.
Outstanding tickets then return `Ready(None)` so the caller can finish locally.
Run `node scripts/web-compute-test.mjs` to check the pool.

The player renders through WebGPU (Bevy's `webgpu` feature, set for wasm in
the runtime's `Cargo.toml`; WebGL2 has no compute for the sky, fog, cloud and
luminance passes). `start_game` mounts the files in `blockloom_core::vfs`,
which every direct read a web run can reach goes through (`vfs::read` rather
than `std::fs::read`), and `web::GameFiles` serves the same table to Bevy's
asset server; the game folder is the empty path. Saves go to localStorage,
and the canvas follows its parent's size. On high-density touch displays
the [quality controller](rendering.md#quality-and-scaling) can reduce a slow
3D scene's resolution while keeping the HUD and input coordinates native.
A game can request full resolution with a resolution scale override of 1.
When a game opens a menu,
`web::want_pointer_lock` releases canvas capture and dispatches
`blockloom-unlock` so the host can release capture on the iframe too.
A phone opens its keyboard only for a real field focused inside the tap, so
the page keeps a hidden one: `web/typing.rs` says which text input is under a
finger (`text_input_at`) and takes what was typed (`type_text`).
Capture asks for raw movement and falls back where that is unsupported. If the
browser drops capture (a new tab, Alt+Tab), the page holds back the free
cursor's movement and asks for a click, so the view can't jump. Closing the tab
while the game holds the mouse asks first: browsers don't let a page block
Ctrl+W outside fullscreen. The opening cover stays up until
`web::game_ready` reports that the world's warm-up has finished. The engine
waits for asset loads and render pipelines, with the usual ten-second warm-up
limit. `just web-smoke` checks actor positions through `web::game_actors`.
Loom's hosted browser test also samples the rendered canvas in Chromium.

A 3D game's page also has Play in VR where the browser has a headset
(`has_vr`; see The browser's side in [VR](vr.md)).

The browser loads actor scripts and game systems the same way. For a
component, the build packages its core wasm modules and the JavaScript
that connects them to the player's [component host](blocks-and-scripts.md#script-sandbox-and-guest-languages).

A standalone core module, such as a Rust or C script, imports
the three host calls from `abi::WASM_MODULE`, each taking a pointer to an
`abi::WasmCall` in its own memory, and the entry points get a null `HostApi`
(the prelude's `web` module swaps in its trampolines). `script.rs`'s
`browser` module instantiates each module once per file and answers the
imports with the same `number_for`/`text_for`/`act_for` the native
`extern "C"` calls use. A panic aborts on wasm, so the prelude's panic hook
logs the message first; the trap then stops that script for the rest of the
game, and its error names the panic.

Chrome's WGSL compiler holds shaders to the spec where naga doesn't, so
`pbr_patch.rs` also rewrites the `let texture = pbr_bindings::...` lines in
Bevy's material shaders on wasm (`patch_handle_lets`).

### Hosted scene streaming

Stage a current player with `just web-player release` and build the current
`blockloom-shell`. With a project open, use this shell command for a hosted
build. The same arguments work with `start-build-game`.

```text
build-game target=wasm32-unknown-unknown path=web-dist streamScenes=true
```

Serve the complete output folder over HTTPS or localhost. The HTML reads
`scenes.json` and checks each compressed part against its SHA-256 filename.
Serve the `.pack` files as raw bytes without a Content-Encoding header.
The player and opening pack can download together. A single later pack
prefetches during startup. With multiple later packs, the runtime requests
each on the first switch to its scene ID. All installed assets stay mounted
for return visits. Use the default Web build for a file opened from disk.

`web_build/stream.rs` looks for shipped media paths and resource IDs in
scene data and in compiled modules attached to each scene. It keeps the
boot scene, shared and unclassified assets, scripts, documents and baked
files in the opening pack. Images stay there if a model could reference
them indirectly. Projects with an undeclared plugin, enabled systems or unresolved script
modules keep all files in the opening pack. A plugin can declare
`web_assets.shared` in its manifest (see [Plugins](plugins.md)).
A hosted pack can expand to at most 512 MiB.

Loom uses the same loader in an opaque frame with a private channel for
pack transfers. Only the site operator can register a player. The desktop
publisher sends the manifest, opening pack and scene packs. Neither HTML
nor the engine is part of a game upload. Before Play, the trusted launcher
calls `web::connect_saves` with that game's browser saves and a callback.
Both direct and worker writes reach the same callback, including deletes.
The website persists entries in IndexedDB, isolated by viewer, game and
draft status. Releases share progress by stable game ID. Older players
without the callback keep hosted saves in memory until Stop.

`scenes.json` also lists `online.players` when the project's multiplayer
setting is on and an engine plugin calls `export_room!`: the host plus the
guest limit, at most 8. Loom then offers **Play online** and exchanges text
with the player through `room_open`, `room_receive`, `room_send` and
`room_save` (see [Engine plugins](plugins.md)).

Code can assemble a filename dynamically. If it could read another scene's
media, pass `sharedAssets=["assets/sounds","assets/models/door.glb"]` with
the build command, using the actual game paths or folders. If those reads
are unknown, omit `streamScenes`. The scan cannot prove what code will read.

`web/scenes.rs` holds the outstanding file lists in each Wasm instance.
The authoritative VM waits at the scene swap after resolving the destination,
including for UI and script requests. The page installs a validated batch in
the renderer's VFS, then sends the batch to the worker. In direct mode the
page alone owns the swap. A failed transfer leaves the request pending so
Retry only downloads the missing pack. The loader never replays input or
reinitializes the world. The standalone build has no pending file lists.

With the release player staged, run `node scripts/web-scene-test.mjs` on
Node 22 or later to check atomic mounts. Run `node scripts/web-scene-smoke.cjs`
with a release shell, Playwright and WebGPU Chromium to export a temporary
three-scene game. It tests block and script transitions, failed and corrupt
downloads, retries and return visits in worker and direct mode. Set
`NODE_PATH` to the directory containing Playwright and `CHROMIUM` to the
browser executable if needed.

## On-screen touch controls

A built game on a touch screen shows a stick and buttons for the input it
reads, so a keyboard game is playable on a phone with no work from its author.
None of it may choose by game, project or starter. The code is in three parts:

- `blockloom-core/src/touch_controls.rs` works out which controls, with no drawing
  and no platform in it.
- `blockloom-ui/src/touch.rs` (`Thumbs`) lays them out, follows the fingers and
  says what is held. A host answers its questions about widgets through `Widgets`.
- A host draws them and feeds the game: `blockloom-runtime/src/touch_controls.rs`
  in the native and Web players, `blockloom-ui/src/play/fingers.rs` with
  `blockloom-gpui/web/src/touch.rs` in Loom's browser player.

- **What the game reads** (`Reads`): `scene_reads` walks every strand with an
  event on top for key and action headers and reporters, plus what a player's
  `CharacterMotor` and `PlayerCamera` use. Scripts, systems and names worked out
  at run time only show up when asked for, so the sensing reads call `note_key`
  and `note_action`, which cost one load until `watch` starts them. More than 12
  new keys at run time is a rebinding screen and adds nothing.
- **Which controls** (`controls`): a two-axis action, a stick axis, or actions
  whose bindings all point one way steer the stick; arrow keys and a full WASD
  set do too, and both sets read apart make two sticks. A right-stick binding
  goes to the second stick. Everything else is a button named after its action or
  key; actions and keys sharing a key share the button, and Escape sits in the top
  corner. Mouse look (a `PlayerCamera`, a mouse delta) makes a drag outside the
  controls turn the view. On Android this uses touch deltas and leaves the
  window cursor free because winit cannot grab it there.
  Mouse buttons alone get no button unless an action has
  them, and actions of player 2 and up read only their gamepad.
- **How they press**: `follow` runs in `Update` before the interface and the
  sensors. Keys go down on `ButtonInput<KeyCode>`; actions are driven by name in
  `publish_sensors`, so a rebind changes nothing and a half-pushed stick reads as
  half. What is held is worked out from the live fingers every frame, never on
  release alone, so a lost release, focus loss, pause or scene change can't leave a
  key down. A finger keeps its control across a scene switch when the new scene
  has the same one.
- **Whose touch it is**: the interface's own buttons and inputs come first, then a
  control, then the game. A claimed finger is left out of `touches`,
  `when the screen is touched` and the interface until it lifts.
- **When they show**: from the start on Android (unless the device says it has no
  touch screen) and on a web page whose main pointer is a finger, and after the first touch elsewhere; a key press or gamepad input
  puts them away and the next touch brings them back. Never on a headset, though a
  Quest is an Android device. A paused game or an open
  dialog keeps only Escape; typing hides them all. `DeviceInsets` and a 16 px
  margin keep them clear of notches, and no control is under 44 px.
- **Where the automatic ones never show**: the editor's Play and Loom's online
  rooms, whose guests send five keys and see no interface.
  `BLOCKLOOM_TOUCH_CONTROLS=1` turns them on in Play and counts touch as in use,
  to try them on a desktop.
- **Art**: an action's `touch_image` replaces the words on its button or on its
  stick's knob, and `touch_label` replaces its name. The label stays the spoken
  name. A picture that is missing or still loading leaves the words. A button for
  a bare key wears the art of an action bound to the same key; with no such
  action, the fix is to make one. No icon is ever guessed from a name.
- **The game's own controls**: any widget with a `touch` (`UiTouch`) is one.
  Hold keeps `action` down under a finger; Stick pushes a two-axis `action`, or
  one action each way, and moves the first widget inside it as the knob.
  `own_controls` collects the ones a press can reach every frame, so one that is
  hidden, disabled, closed or behind a dialog lets go by itself, as does a pause.
  They go through the same fingers, keys and actions as the automatic ones, work
  in every player and in Play, and answer the mouse too. One smaller than 44 px
  answers in 44 px. Without a pressed look, a held one fades to 60%.
- **Both together**: `Controls::without` takes away the automatic control of every
  action a control on screen drives, and the rest stay. It comes back when that
  one is hidden. Automatic ones are laid out around the game's own. A `touch_only` widget shows by the same rule as the automatic
  controls, even with those switched off.
- **Turning them off**: `settings.input.touch_controls`, on by default and left
  out of the document until it is off, stops the automatic ones and the drag that
  turns the view. The Input actions page has the switch.
- **Loom**: the export keeps every touch field. Loom refuses folder paths, so a
  `touch_image` and each picture in an interface or a packed screen travels as a
  Library id (`interface::pictures`). `ui_frame` sends the automatic controls as
  paint items after the interface's own, and the page draws both. Older players
  ignore these fields, so `PACK_VERSION` stays.

`docs/interface.md` has the steps an author follows. `touch_controls::problem`
says what a widget's `touch` is missing, for the Problems panel.

A script that only compares names inside its key event asks for nothing, so it
gets no button: read an action instead. A tap on the world is a touch, not a mouse
click, except in Loom's browser player, where it is both.

Tests: `cargo test -p blockloom-core touch_controls`, `cargo test -p blockloom-ui
--test fingers`, `cargo test -p blockloom-runtime --lib touch_controls`, `cargo
test -p blockloom-app --test loom_export`, and `test/touch-controls.test.js` in
Loom.

## Android exports

See [Android and Google Play](../android-play.md) for the release procedure.
`build::build_android_with_config` makes an APK or stages a versioned Play
release. Both use the same native game pack and aapt2 resources. Only a game
with multiplayer enabled selects the QUIC player and requests INTERNET.
`android::players` selects a stock player by target and capability and checks
its digest against the editor's release index. Engine plugins get a custom
player through `project_runtime::build_for`. An installed editor can use
the same path to build a missing stock player from the kit. A damaged
download fails the integrity check and requires a reinstall.

The native activity draws its own UI. The manifest uses
[`allKnown`](https://developer.android.com/guide/topics/manifest/activity-element#config)
so changes such as Android applying a system overlay reach the running game
without recreating the activity. Suspend leaves the event loop available for
resume. Destroy exits it so the Android UI thread can finish teardown.

`android::native` checks the ELF machine, load alignment and runtime entry point
for each ABI. The player's `.blockloom.abi` section records the script, compiled
logic, game pack and plugin versions. The exporter reads them with the NDK
and rejects mismatches before signing, even on the same editor version.
It checks every direct dependency against the libraries in that
ABI and the NDK's public system library list at the minimum API level. It adds
the matching C++ runtime when required. APK reuse checks the hashes of both
outputs. `android::play` keeps crash symbols, signs the bundle with jarsigner
and generates test splits with bundletool. It checks their signatures,
alignment and contents and measures the base module separately when the
download includes asset packs. The local test splits use the debug key. The
upload key stays outside the project. The exported pack drops the signing
path and alias on every platform. Background tools and compilers discard
inherited signing variables. The signer receives its passwords explicitly.
The report records the upload certificate's
SHA-256 and the release carries a public PEM. `android::listing` prepares
non-destructive local store files and validates the phone artwork and text.
Capture requires the selected game to hold focus before and after screencap.
For manual registration, `android::registration` builds a separate APK
containing the Console snippet. It verifies the requested signing identity
before moving the proof to the selected location. Game builds reject that
registration file in their assets.

## Dedicated host exports

The host desktop target can use `BuildOptions::dedicated` to package the
server next to its own `game/` and launch instructions. The editor chooses
the sibling `blockloom-server` binary. This export uses the same content
digest and script build as a desktop game. It seals Workbench, rejects
engine adapters and skips window decorations and DLSS. Both dedicated and
Android builds use `ExportStaging` to replace the output folder and ZIP
only after successful assembly. See [native multiplayer](../multiplayer-lan.md).

## Android devices and the emulator

An Android build with VR headset on is for a standalone headset instead of a phone
(see Running a game on a headset in `vr.md`). On a headset, Android auto-pause
uses OpenXR input focus. A visible game behind the system menu stays paused.
For a headset APK, hand tracking is optional. The Quest manifest includes the
Horizon OS and Oculus names for the same permission. A headset AAB targets
Android XR. It requires OpenXR and controllers, launches in unmanaged full
space and omits the Meta permissions. The export checks the player's OpenXR
capability and loader for each ABI. It rejects Meta room access on Android XR.
Graphics modes need no extra Android permissions. Only a headset APK with
`set-android-settings headset=true roomSurfaces=true` declares
`com.oculus.permission.USE_SCENE` and `com.oculus.permission.USE_ANCHOR_API`.
The [room plugin](../../plugins/meta-room/README.md) has a separate runtime
permission check. Its engine crate uses the
[custom player build](../android-play.md#build-a-custom-player).
Android exports pass `android::NATIVE_LINK_ARGS` to the final link of both
the stock and project player, compiled blocks and native scripts. These
include 16 KB ELF load alignment and a build ID for matching crash symbols.
The flags participate in each artifact's build stamp. Before reusing a player,
both export paths check the engine sources and the vendored OpenXR bridge.
Regaining focus only resumes a game that lost focus while playing.

APK builds strip a copy of each library before alignment. Play bundles carry
matching native debug symbols in bundle metadata. The release folder keeps
the same tables in `native-debug-symbols.zip`. For local crash diagnosis,
`android::crashes` verifies both file hashes, matches library names and
build IDs to the report, and resolves only game frames through the NDK.

`android::smoke` checks the package before installing the APK or AAB splits.
It uses the device clock from just before launch and follows the new game
PID through two frame markers. Android 17 can replace the foreground task
during an update. Before the game starts, the check can follow one explicit
System UI relaunch of that activity. An observed process must have exited
cleanly. The replacement needs its own start and two frames. A panic, a
memory kill or a restart after the game starts fails the check.
The panic report includes the Android `RustPanic` tag. `device_log` keeps a
separate logcat cursor per device so polling in the editor leaves the
device's log buffers intact.

The GPUI Devices tab (`blockloom-gpui/src/devices`) lists the devices and
emulators visible to adb. The editor probes OS version, CPU ABIs and page
size before choosing a player. ADB probes, input, captures, installs and
launches time out even when a stalled emulator is still listed as online.
`blockloom-core/src/android.rs` manages adb and the virtual devices.
`android_tuning.rs` selects boot settings.

An embedded emulator boot is `-no-window`, and `-gpu auto` falls back to
software drawing once the window is hidden, so `android::start_emulator`
defaults to `-gpu host`. For an Android 10 x86_64 image it uses `-gpu swangle`
to provide OpenGL ES 3.1. `BLOCKLOOM_EMULATOR_GPU` overrides either default.
The editor can raise `-cores` and `-memory` above the AVD's own `config.ini`
settings. It also passes `-no-metrics` and `-grpc <port>`. Its output
goes to `emulator-<avd>.log` in the data dir and the child is tracked, so a
boot that dies (no hypervisor, a bad GPU mode) shows up as
`EmulatorState.failure` on the next status read instead of a five minute
wait. `EmulatorStatus.acceleration` is `emulator -accel-check`'s answer
(`/dev/kvm` hints on Linux), asked once when good and every 30 s when not.
The default AVD selects arm64-v8a or x86_64 for the host. An x86_64 host can
also install the Android 16 Google APIs image with 16 KB pages for delivery
testing. The ordinary emulator image stays available.

The GPUI `Mirror` in `blockloom-gpui/src/devices/mirror.rs` owns a
`screen::Session` for the selected serial. Frames and input run outside
the editor command queue. The mirror keeps the newest decoded frame,
ignores clicks in the margins and releases a touch when the window loses
focus.

For an emulator with a known `android::emulator_grpc_port`, the session
uses `streamScreenshot` and `sendTouch` in `blockloom-app/src/screen/grpc.rs`.
Otherwise it reads PNGs from a persistent `adb shell screencap -p` loop
(`stream.rs`). Both paths deliver JPEG data URLs through `frames.rs`.
The adb input channel (`shell.rs`) sends keys and coalesces pointer moves
while waiting for the device. It uses `input motionevent` or falls back to
tap and swipe. The shell and MCP still expose the single-frame
`android_mirror_*` commands.

# Blockloom

Build games out of blocks, in 2D or in 3D.

Blockloom is a desktop game engine with a Scratch-style block editor. A project
is a world and a cast of actors; each actor has its own canvas of blocks, and
pressing Play opens the world in a real renderer with real physics and runs
them.

- **One vocabulary, two dimensions.** The same `go to`, `push` and `turn` blocks
  drive a sprite in a 2D world or a mesh in a 3D one. A project says which it
  is, and a `z` coordinate is simply ignored in 2D.
- **Real physics.** Every actor can be static, dynamic or kinematic, with
  gravity, bounce and friction, via Rapier.
- **Blocks that sense the world.** `key down?`, `touching?`, `distance to`,
  `my x position`, `timer`, the mouse - all readable inside any value slot.
- **[Sound](docs/audio.md).** Make sound effects, place them on actors,
  caption a bell through a doorway and change a score on the beat.
- **Your own blocks.** Custom commands and reporters with named inputs, as in
  Scratch's "My Blocks".

## Building

### Prerequisites

- Rust installed through `rustup`. The repository pins Rust 1.100.0 in
  `rust-toolchain.toml`; rustup selects and installs it when needed.
- `just`, Git, a C/C++ compiler and the platform's native linker.
  On Windows, use the MSVC Rust toolchain and Visual Studio C++ build tools;
  on macOS, install the Xcode command-line tools.
- Only for the optional Qt builds and QML tooling, Qt **6.12 or newer**, including development headers and build tools for
  Core, Gui, Qml, Quick, Quick Controls 2, Quick Dialogs 2 and Multimedia.
  QtGui private headers are needed for the Linux Wayland HDR integration.
  Use a Qt kit matching your compiler and architecture. Set `QMAKE` to its
  `qmake` executable if it is not discoverable as `qmake6` or `qmake` on PATH.
- Bash, curl, tar, patch, and `sha256sum` (or `shasum`) for preparing patched
  dependencies. On Windows, put the Git Bash tools on PATH.
- On Linux: `pkg-config` and development libraries for ALSA, udev, Wayland,
  xkbcommon, X11/XCB, Fontconfig, EGL and OpenGL, plus a working Vulkan loader
  and GPU driver. Install `lld` and Python 3 for linking and cache cleanup.
  The [CI setup](.github/actions/package-setup/action.yml) lists Ubuntu packages.
- On Windows: a working Vulkan GPU driver. Dependency preparation downloads
  pinned Vulkan headers; a full Vulkan SDK is optional.

The first build needs network access for Rust dependencies, the pinned
`blockstitch` Git dependency, and patched dependency archives. A sibling
`blockstitch` checkout is not required.

### Blockloom Hub

`just hub-run` builds the workspace and opens the separate Hub window. It lists
projects, saves each project's chosen editor, imports prepared release bundles
and builds local repositories into its per-user installations directory. Release
versions remain separate and projects change versions only through an explicit
selection. Rust is required in each release bundle; Java, Android SDK, NDK and
Android Rust targets have optional import checkboxes.

The development Hub requires Python 3.11+ on PATH, or
`BLOCKLOOM_HUB_PYTHON` set to the Python executable. Get a release accepts an
HTTPS catalog or the GitHub CLI setting for private `Blockworked/Blockloom`
releases using your `gh auth login` session. Shipping Python runtime packaging
is still pending. Local builds open an
installation options dialog before replacing their current editor. Java, Android
SDK/NDK and both Android Rust targets are selected by default. The Hub downloads
these tools, including the emulator and its system image, into the editor
installation using the repository's Android version requirements, without copying
local Java or Android installations. The Hub can
cancel builds, keeps build logs, and blocks rebuilding installations or changing
projects that are in use. See
[the Hub plan](docs/hub-plan.md) for current behavior and remaining work.
Changing a project's editor offers a ZIP backup, enabled by default. Backups
preserve the old editor selection and project files under the Hub's `backups`
folder; Show backup opens that folder after the change.

The Build artifacts workflow compiles the editor and native player separately for Windows,
Linux and macOS. All three packaging jobs share one Web player built on Linux.
Each build has its own Cargo cache.
Release runs for `X.Y.Z` tags matching the workspace version, or a manual
existing-tag dispatch. It builds native and web players with the `dist` profile,
[registers the shared player on Loom Canary](docs/architecture/shipping.md#loom-canary-registration),
then publishes editor and Hub archives and `blockloom-catalog.json`. Editor archives
include the GPUI editor, the pinned Rust compiler, web support and optional Android Rust targets.
The standalone GPUI Hub includes its own project and installation service.
macOS packages target macOS 27 using GitHub's `xcode-27` runner.
Windows packages use Visual Studio 2026 on `windows-2025-vs2026`.

### Editor And Runtime

Run from the repository root:

```bash
just build                  # release build including the GPUI editor, Hub and runtime
just hub-replace            # rebuild and reinstall only the Hub
./target/release/blockloom   # Windows: target\release\blockloom.exe
just run                    # build, then launch the editor
```

GPUI is the default for both desktop applications. The editor runs the
`blockloom-runtime` executable beside it for Game and Play. The Hub runs
separately as `blockloom-hub`. See the [GPUI guide](blockloom-gpui/README.md)
for supported controls, Linux GPU sharing and the compatibility stream.

To build both Qt applications separately, use `just build-qt`. Launch them
with `just run-qt` or `just hub-run-qt`. Their executable names are
`blockloom-qt` and `blockloom-hub-qt`. An explicit `cargo build --workspace`
includes these optional applications and requires Qt.

`just` Cargo recipes automatically generate patched Bevy/wgpu sources in
gitignored `.patched-deps/` from the small in-repo patches. Before running
Cargo directly on a fresh checkout, prepare them explicitly:

```bash
just prepare-patched-deps
cargo build --locked
./target/debug/blockloom
cargo fmt --all --check
just test
just qml-test               # Qt Quick interaction/layout tests (no build needed)
xvfb-run -a just smoke      # end-to-end flows through the shell: edit, Play, Build, run the player
xvfb-run -a just corpus     # play each corpus project to a fixed tick, held to tests/corpus/
```

See [patches/README.md](patches/README.md) for patch preparation and maintenance.
QML is compiled into the optional Qt editor. For live QML iteration,
use the preview workflow below.
For QML tests, put Qt 6's `qmltestrunner` on PATH or set `QMLTESTRUNNER`
to its executable.
Node.js is not needed to build the Qt editor (only for the optional
shell-backed MCP package in `mcp/`). The built-in desktop MCP server ships as
`blockloom-mcp` beside the editor and is set up from the AI dialog.

### Build Cache Budget

On Linux and Windows, `just build`, `just player`, `just web-player`,
`just test`, `just replace` and `just qml-preview` clean build caches around
compilation.
The default budget is **20 GiB** for the whole `target` tree, including the
web build. Set `BLOCKLOOM_TARGET_LIMIT_GIB` to change it.

Cleanup removes the oldest incremental crate caches first. If that is not
enough, it removes older profile caches (`deps`, `build`, `.fingerprint` and
`examples`). Final binaries and staged players are preserved. Evicted caches
are recreated by the next build, which may take longer.

```bash
just prune-target --dry-run          # inspect usage and proposed cleanup
just prune-target                   # clean without building
BLOCKLOOM_TARGET_LIMIT_GIB=30 just replace
```

This is a cleanup budget, not a filesystem quota: builds may temporarily exceed
it. Locked profiles are skipped and retried on the next cleanup. Protected
outputs can also keep usage above the budget; the cleaner reports this.
QML preview keeps its current profile's resource manifests. Direct Cargo
commands need a separate `just prune-target` afterward. `CARGO_TARGET_DIR` and
`CARGO_BUILD_BUILD_DIR` are respected; an external build directory counts
toward the same budget.

### QML Hot Reload

With Python 3 and Qt 6.12's QML tooling installed, run:

```bash
just qml-preview                       # build the Qt editor, then watch QML edits
just qml-preview --profile dev         # use the debug build instead
just qml-preview --output session.qtd  # record input for a later session
just qml-preview --replay session.qtd  # restore a recorded session
just qml-preview --build-only          # build and print the preview command
```

The launcher uses `QMAKE` (or `qmake6`/`qmake` on PATH) to select Qt and runs
that kit's `qmlpreview`, avoiding older tools on PATH. It passes the active
resource manifests for Blockloom and Blockstitch so embedded `qrc:` URLs map
to source files. Local Blockstitch QML edits work after `just blockstitch-local`.
Pass application arguments after `--`.

Save an existing QML file to update the running editor. Colors, dimensions,
bindings and function bodies can update while preserving UI state. Structural
changes can recreate objects; use `restart` at the preview prompt if needed.
Use `help` for commands and `quit` to end the session. Set
`QMLPREVIEW_HOTRELOAD=0` to compare with full scene reloads.

The opt-in `blockloom-qt/qml-preview` Cargo feature enables QML debugging.
Only use it for development. Run `just build-qt` again before installing or
distributing the editor. Rust/C++ edits and new QML module files still need a
rebuild. Verify final changes with a normal build and fresh launch.

### Game Players

`just player` builds the optimized native player and stages it under
`target/release/players/<host-target>/` for exporting games from the editor.
Build and stage other native platforms' players on those platforms.
`just replace` reuses the optimized release runtime built with the editor as
the native player, avoiding a separate compilation and fat LTO. Use
`BLOCKLOOM_NATIVE_PROFILE=dist just replace` for the full shipping optimization,
or stage it separately with `just player`. The status row shows Native waiting
for the editor build, then staging the runtime.
The optional DLSS build is `just player-dlss`; it requires the separately
downloaded NVIDIA SDK and additional Vulkan/clang tooling.

For Android, use the Hub's Android tools or install **JDK 25** and put its
`bin` folder on PATH. In **App settings > Android**, check the SDK and NDK
folders, install the SDK packages and review their licenses. Blockloom uses
platform Android 36, build-tools 36.0.0 and NDK 27. Install bundletool for
Google Play. From a checkout, install the Rust targets and check the tools.

```bash
rustup target add aarch64-linux-android x86_64-linux-android
just android-check
```

Use an APK for device testing. To ship to Google Play, set a permanent app
ID and version in Project settings, select **Android (arm64)** in **Build
game**, and create or select an upload key. Choose **Google Play App Bundle**
to produce a signed AAB with crash symbols, checked APK splits and a release
report. Use **Open listing** to prepare screenshots and store artwork.
Both formats require Android 10 (API 29) or newer.
See [Android and Google Play](docs/android-play.md) for setup, device tests,
command-line builds and the Play Console checklist.

Start a 2D or 3D **LAN co-op** project for a multiplayer example. Desktop and Android
players can host games, join by invitation, discover announced games and
play together with a matching build. Choose the current desktop target
and **Build a dedicated server** for a separate host ZIP. Use `just server`
to build the standalone executable from source. Across different networks,
run a private relay with the server or build a small one with `just relay`.
See [Native multiplayer](docs/multiplayer-lan.md).

For a Quest, enable **VR headset** in the project's Android settings and
build for ARM64. The [VR Starter](docs/architecture/vr.md#graphics-modes-and-frame-timing)
has a wrist menu for graphics modes, refresh rate and frame timing.
For mixed reality games, the optional [Meta room surfaces plugin](plugins/meta-room/README.md)
adds blocks for pointing at live depth or a saved room layout. Run
`just meta-room-plugin` to stage the plugin folder or `just meta-room-plugin-archive`
to create an installable ZIP in `target/plugins/meta-room-registry/archives/`.

For the WebGPU player:

```bash
rustup target add wasm32-unknown-unknown
just web-tools
just web-player
```

`just replace` uses `just web-player release` for faster optimized web rebuilds.
The first release build creates its own dependency cache; subsequent builds use
incremental compilation. For the fat-LTO shipping build, run `just web-player`
or `BLOCKLOOM_WEB_PROFILE=dist just replace`. Both profiles build only the wasm
library, avoiding an unused executable. Runtime speed and file size may differ
between profiles; choose `dist` for final shipping builds.

Then select the Web target in the Build dialog. `just web-tools` installs the
`wasm-bindgen` CLI matching Cargo.lock. Built web games require a browser
with WebGPU support.

## Layout

| Crate | What it is |
| --- | --- |
| `blockloom-gpui` (`blockloom`) | default desktop editor |
| `blockloom-gpui/hub` (`blockloom-hub`) | separate GPUI project and installation manager |
| `blockloom-qt` and `blockloom-hub` | optional Qt editor and Hub |
| `blockloom-app` | every command the editor issues, and the state it edits |
| `blockloom-runtime` | the game world: a Bevy app running the blocks |
| `blockloom-core` | the shared engine: scene, blocks, VM, project files |
| `blockloom-protocol` | the editor-to-runtime wire format |

The block editor itself - canvas, dragging, snapping, the value expression
system - is [blockstitch](https://github.com/Blockworked/blockstitch), shared
with [Blockwork](https://github.com/Blockworked/Blockwork).

See [AGENTS.md](AGENTS.md) for the architecture in more detail.

## License

Blockloom is licensed under the GNU Affero General Public License v3.0 or
later. See [LICENSE](LICENSE) for the full text.

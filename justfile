name := "blockloom"
appid := "com.blockworked.Blockloom"

set allow-duplicate-variables

[unix]
set shell := ["sh", "-cu"]

[windows]
set shell := ["cmd.exe", "/Q", "/C"]

[unix]
TARGET := "target/release/blockloom"

[windows]
TARGET := "target/release/blockloom.exe"

LIBDIR := "/usr/lib/blockloom"

mkdir-cargo := if os() == "windows" { 'if not exist .cargo mkdir .cargo' } else { 'mkdir -p .cargo' }

# This machine's target triple, spelled the way `blockloom_core::build` spells
# it - the two have to agree for the exporter to find a staged player.
host-target := if os() == "windows" {
    if arch() == "aarch64" { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
} else if os() == "macos" {
    if arch() == "aarch64" { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" }
} else {
    if arch() == "aarch64" { "aarch64-unknown-linux-gnu" } else { "x86_64-unknown-linux-gnu" }
}

players-dir := if os() == "windows" { 'target\release\players\' + host-target } else { "target/release/players/" + host-target }

mkdir-players := if os() == "windows" { 'if not exist "' + players-dir + '" mkdir "' + players-dir + '"' } else { 'mkdir -p "' + players-dir + '"' }

copy-player := if os() == "windows" { 'copy /Y target\dist\blockloom-runtime.exe "' + players-dir + '"' } else { 'cp target/dist/blockloom-runtime "' + players-dir + '/"' }

# Pinned DLSS SDK (NVIDIA/DLSS tag) matching dlss_wgpu 5.0.0's version chart.
# Fetched sparse by `just dlss-sdk` into gitignored `third-party/dlss`, so
# every clone gets it with one command instead of carrying 750MB.
dlss-version := "v310.7.0"
dlss-sdk-dir := justfile_directory() + "/third-party/dlss"

# Absolute, as dlss_wgpu's build script demands. Only consumed when the
# `dlss` cargo feature builds, so plain builds ignore it, present or not.
export DLSS_SDK := dlss-sdk-dir

rm-cargo-cfg := if os() == "windows" { 'if exist .cargo\config.toml (del /F /Q .cargo\config.toml)' } else { 'rm -f .cargo/config.toml' }

default: build

# Recreate local patched crates without committing dependency source trees.
# The wrapper finds Git Bash on Windows, where it is usually not on PATH.
prepare-patched-deps:
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/run-bash.py scripts/prepare-patched-deps.sh

# Default editor and Hub use GPUI. Keep the runtime and worker beside them.
build *args: prepare-patched-deps
    {{if os() == "linux" { "python3 scripts/prune-target.py --run" } else if os() == "windows" { "python scripts/prune-target.py --run" } else { "" }}} cargo build --release --workspace {{args}}

# Trim old caches, preserving final binaries and staged players.
prune-target *args:
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/prune-target.py {{args}}

run: build
    {{TARGET}}

# Every Hub command (projects, installs, downloads, builds) without the Hub
# window: the small Rust tool the window runs as `blockloom-hub --hubctl`.
hub *args:
    cargo run -q -p blockloom-hub-state --bin blockloom-hubctl -- {{args}}

# Build the workspace and open the separate Hub window.
hub-run: build
    target/release/blockloom-hub{{if os() == "windows" { ".exe" } else { "" }}}

# Rebuild and reinstall only the Hub. The optional argument limits Cargo jobs.
hub-replace jobs="": (hub-build jobs) hub-install

hub-build jobs="": prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/prune-target.py --run cargo build --release -p blockloom-hub {{if jobs == "" { "" } else { "--jobs " + jobs }}}

[linux]
hub-install:
    sudo install -Dm0755 target/release/blockloom-hub /usr/lib/blockloom-hub/blockloom-hub
    sudo ln -sf /usr/lib/blockloom-hub/blockloom-hub /usr/bin/blockloom-hub
    sudo install -Dm0644 res/blockloom-hub.desktop /usr/share/applications/blockloom-hub.desktop
    sudo install -Dm0644 res/icons/blockloom.png /usr/share/icons/hicolor/256x256/apps/blockloom-hub.png

[windows]
hub-install:
    python scripts/install-windows.py hub-install

[macos]
hub-install:
    @echo 'Hub build is in target/release/blockloom-hub - run it from there.'

[linux]
hub-uninstall:
    sudo rm -rf /usr/lib/blockloom-hub
    sudo rm -f /usr/bin/blockloom-hub /usr/share/applications/blockloom-hub.desktop /usr/share/icons/hicolor/256x256/apps/blockloom-hub.png

[windows]
hub-uninstall:
    python scripts/install-windows.py hub-uninstall

[macos]
hub-uninstall:
    @echo 'Hub runs from target/release/blockloom-hub - nothing installed.'

# Open the optional offline NPC workshop with a trusted native runtime.
skill-lab folder runtime: prepare-patched-deps
    cargo run --locked -p blockloom-core --example skill_lab -- "{{folder}}" "{{runtime}}"

# A shell onto the backend: each line is a command, each answer is JSON.
# Builds the whole workspace first so Play has `blockloom-runtime` beside it.
shell *args: prepare-patched-deps
    just build
    cargo run -p blockloom-app --bin blockloom-shell -- {{args}}

# The player a built game ships: the same runtime, compiled as hard as the
# `dist` profile asks, staged where the exporter looks for it. `just build`
# keeps its quicker link, so this is a deliberate step before shipping games.
# Other platforms' payloads come from running this there - see `stage-player`.
player: prepare-patched-deps
    {{if os() == "linux" { "python3 scripts/prune-target.py --run" } else if os() == "windows" { "python scripts/prune-target.py --run" } else { "" }}} cargo build --profile dist -p blockloom-runtime
    {{mkdir-players}}
    {{copy-player}}

# Plays a built 3D game on a VR headset. Start SteamVR (or another OpenXR
# runtime) and connect the headset first. See docs/architecture/vr.md.
vr game: prepare-patched-deps
    cargo run --release -p blockloom-runtime -- --play "{{game}}" --xr

# The DLSS SDK, fetched once per clone: a sparse checkout (headers, link
# stubs, redistributable DLLs, programming guides - about 260MB, not the full
# 750MB tree) pinned to `dlss-version`. Cloning it means accepting NVIDIA's
# SDK license (see third-party/dlss/LICENSE.txt once fetched).
dlss-sdk:
    #!/usr/bin/env bash
    set -euo pipefail
    dir="{{ dlss-sdk-dir }}"
    want="{{ dlss-version }}"
    if [ -d "$dir/.git" ]; then
        have="$(git -C "$dir" describe --tags 2>/dev/null || echo unknown)"
        if [ "$have" = "$want" ]; then echo "DLSS SDK $want already at $dir"; exit 0; fi
        echo "DLSS SDK is $have, want $want - re-fetching..."
        rm -rf "$dir"
    elif [ -e "$dir" ]; then
        echo "$dir exists and is not a git checkout - remove it first"; exit 1
    fi
    mkdir -p "$(dirname "$dir")"
    git -c advice.detachedHead=false clone --depth 1 --branch "$want" --filter=blob:none --sparse https://github.com/NVIDIA/DLSS.git "$dir"
    git -C "$dir" sparse-checkout set --no-cone \
        '/include/' '/LICENSE.txt' '/README.md' '/utils/' \
        '/lib/Linux_x86_64/*.a' '/lib/Linux_x86_64/rel/' \
        '/lib/Windows_x86_64/x64/' '/lib/Windows_x86_64/rel/' \
        '/doc/DLSS_Programming_Guide_Release.pdf' '/doc/DLSS-RR Integration Guide.pdf'
    du -sh "$dir"

# The DLSS player: the same runtime with Bevy's `dlss` path linked in, for
# NVIDIA RTX machines on Windows or Linux (macOS has no Vulkan DLSS path).
# Needs the SDK (`just dlss-sdk`), a Vulkan SDK, clang, and agreement to
# NVIDIA's SDK license. The redistributable DLLs are staged beside the
# payload automatically; before shipping games, add the section 9.5 license
# blurb from the programming guide (now at third-party/dlss/doc/) as
# DLSS_LICENSE.txt beside the staged player - builds then carry it along.
# A run without the DLLs falls back to TAA plus spatial. Never for web.
[unix]
player-dlss: dlss-sdk prepare-patched-deps
    @if [ "$(uname -s)" = "Darwin" ]; then echo "DLSS needs Windows or Linux (Vulkan RTX); macOS has no path."; exit 1; fi
    @if [ ! -f "${VULKAN_SDK:-/usr}/include/vulkan/vulkan.h" ]; then echo "Need a Vulkan SDK with headers (VULKAN_SDK, default /usr on Linux)."; exit 1; fi
    VULKAN_SDK="${VULKAN_SDK:-/usr}" cargo build --profile dist -p blockloom-runtime --features dlss
    {{mkdir-players}}
    {{copy-player}}
    cp "{{ dlss-sdk-dir }}/lib/Linux_x86_64/rel/"*.so.* "{{players-dir}}/"
    @echo 'Staged the DLSS player. Add DLSS_LICENSE.txt beside it in {{players-dir}} (section 9.5 blurb), or runs fall back to TAA.'

[windows]
player-dlss: dlss-sdk prepare-patched-deps
    @if "%VULKAN_SDK%"=="" (echo Set VULKAN_SDK to your Vulkan SDK - the Lunarg installer sets it system-wide. && exit 1)
    @if not exist "%VULKAN_SDK%\Include\vulkan\vulkan.h" (echo VULKAN_SDK=%VULKAN_SDK% has no Vulkan headers. && exit 1)
    cargo build --profile dist -p blockloom-runtime --features dlss
    {{mkdir-players}}
    {{copy-player}}
    copy /Y "{{ replace(dlss-sdk-dir, '/', '\') }}\lib\Windows_x86_64\rel\nvngx_dlss.dll" "{{ replace(players-dir, '/', '\') }}\"
    copy /Y "{{ replace(dlss-sdk-dir, '/', '\') }}\lib\Windows_x86_64\rel\nvngx_dlssd.dll" "{{ replace(players-dir, '/', '\') }}\"
    @echo Staged the DLSS player. Add DLSS_LICENSE.txt beside it in {{players-dir}} (section 9.5 blurb), or runs fall back to TAA.

# Put a player built on another machine where the exporter will find it.
# An export platform carries one already; this is for trying a player of your
# own: run `just player` there, bring the file here, name its target triple.
[windows]
stage-player target file:
    if not exist "target\release\players\{{target}}" mkdir "target\release\players\{{target}}"
    copy /Y "{{ replace(file, '/', '\') }}" "target\release\players\{{target}}\{{ if target =~ 'windows' { 'blockloom-runtime.exe' } else { 'blockloom-runtime' } }}"

[unix]
stage-player target file:
    mkdir -p "target/release/players/{{target}}"
    cp "{{file}}" "target/release/players/{{target}}/{{ if target =~ 'windows' { 'blockloom-runtime.exe' } else { 'blockloom-runtime' } }}"

# What another computer needs to build games for this one: run it here, then
# there `blockloom-shell --eval 'add-export-platform file=<the ZIP>'`. On
# Windows, once: `rustup target add x86_64-pc-windows-gnullvm`.
export-platform: build
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/export-platform.py pack

# The engine that links engine plugins for another desktop on this one, into
# that desktop's export platform ZIP or folder. Needs `pip install ziglang`,
# Ninja and `rustup target add` for the platform's Rust target.
export-engine platform:
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/export-platform.py engine "{{platform}}"

# Web player (Phase 8): the runtime for wasm32-unknown-unknown, drawing
# through WebGPU, with --no-default-features - no Solari ray tracing and no
# Basis/KTX2 C++ codecs (web builds ship PNG/JPEG). Blocks run on the VM;
# scripts compile to wasm modules of their own. Needs, once:
# `rustup target add wasm32-unknown-unknown` and `just web-tools`.
web-check: prepare-patched-deps
    cargo check -p blockloom-runtime --no-default-features --features plugins,xr --target wasm32-unknown-unknown

# The wasm-bindgen CLI matching Cargo.lock's wasm-bindgen, which the glue
# generator has to match exactly.
web-tools: prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/web-tools.py

# The web player, staged beside the editor where the Build dialog looks for
# it (players/wasm32-unknown-unknown/: the wasm and its JS glue). `dist` is
# what games ship; `release` links much faster for trying things out.
web-player profile="dist": prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/run-bash.py scripts/web-player.sh {{profile}}

# Builds a project folder for the browser: one self-contained .html under
# out/, exactly what the Build dialog's Web target makes. Open it from disk
# or host it anywhere static (`just web-serve`).
web-build project out="web-dist" profile="dist": prepare-patched-deps
    just web-player {{profile}}
    cargo build --release -p blockloom-app --bin blockloom-shell
    printf 'open-project path=%s\nbuild-game path=%s target=wasm32-unknown-unknown\n' "$(realpath '{{project}}')" "$(realpath -m '{{out}}')" \
        | BLOCKLOOM_PLAYERS="${CARGO_TARGET_DIR:-target}/release/players" "${CARGO_TARGET_DIR:-target}/release/blockloom-shell" --no-state

# Static host for a web build, for browsers that won't run a page from disk.
web-serve dir="web-dist" port="8080":
    cd "{{dir}}" && python3 -m http.server {{port}} --bind 127.0.0.1

# Headless check of a built page: it unpacks, the world builds, scripts open
# and actors move. Needs Playwright (`npm i -g playwright`) and WebGPU in its
# Chromium; software Vulkan (lavapipe) is enough.
web-smoke page *args:
    NODE_PATH="$(npm root -g)" node scripts/web-smoke.cjs "{{page}}" {{args}}

# Only the exporter receives the signing environment.
_android-shell: prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-players.py --build-shell

# Android toolchain probe (Phase 6.5): SDK/NDK/JDK/Rust targets, no device
# needed. Same code the App Settings dialog reports.
android-check: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py check

# Connected devices known to the configured Android SDK.
android-devices: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py devices

# Package the same stock players for every desktop release.
android-players $BLOCKLOOM_ANDROID_PLAYERS_NDK="": prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-players.py

# Verify both player variants and signing in a disposable editor install.
android-release-test $BLOCKLOOM_TEST_DEVICE="" $BLOCKLOOM_TEST_PEER="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/test-android-export.py

# Show the terms without accepting them.
android-licenses: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py licenses

# Android SDK install (Phase 6.5): the bootstrap download plus the pinned
# packages through sdkmanager. Same code the Settings button runs; licenses
# stay unaccepted until `android-accept-licenses accept=true`.
android-sdk-install: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py sdk-install

# Builds a project folder into a signed APK, exactly what the Build dialog's
# Android rows make: the NDK cross-builds the runtime into lib/<abi>/, the
# game folder stages under the APK's assets, and the debug keystore - or the
# project's release key with BLOCKLOOM_ANDROID_STORE_PASS - signs it. First
# run needs the network for the target's crates.
android-build $project $out="android-dist" $triple="aarch64-linux-android": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py apk

# Download and verify the pinned Google bundletool.
android-bundletool-install: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py bundletool-install

# Export a signed Play release with optional x86_64 support and install-time media packs.
android-play $project $out="android-dist" $x64="false" $packs="false": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py play

# Recreate Play delivery with the local debug key on one selected device.
android-test-bundle $bundle $device: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py test

# Prepare screenshots, text and artwork in a folder shared by releases of one game.
android-listing $bundle: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py listing

android-capture $bundle $device: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py capture

android-check-listing $folder: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py check-listing

# Read a native stack trace with the matching Play export's symbols.
android-symbolize $bundle $crash_log: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py symbolize

# Remove the OS keyring entries for this project's signing key.
android-forget-passwords $project: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py forget

# Add the optional Android 16 image with 16 KB pages.
android-page-image-install: _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py page-image-install

# Create a virtual device on Android 15 or Android 16 with 16 KB pages.
android-avd-create $name="" $page16k="false": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py avd-create

# Boots an AVD and waits up to waitSecs for adb to see it booted: 5 minutes
# when unset, 0 to return right after spawning. Empty names the managed
# default, created on the spot when no AVDs exist at all. headless=true
# hides the host window for the editor's embedded view.
android-emulator-start $avd="" $wait="300" $headless="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py emulator-start

# Stops the running emulator on serial (empty stops the only running one;
# a physical serial is refused).
android-emulator-stop $serial="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py emulator-stop

# Installs an APK on a connected device or emulator and launches it
# (`android-device-status` lists the serials when several are attached).
android-install $apk $app $device="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py install

# Show Blockloom markers and crash reports from the device log.
android-logcat $device="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py logcat

# Read the device log. A persistent shell remembers its position between polls.
android-logcat-tail $device="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py logcat-tail

# Typecheck both ABIs and network modes with the packaging toolchain.
android-runtime-check $BLOCKLOOM_ANDROID_PLAYERS_NDK="": prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-players.py --check

# Build the headless host for a locally installed desktop game.
server: prepare-patched-deps
    cargo build --locked --release -p blockloom-runtime --no-default-features --features dedicated --bin blockloom-server

# A private game relay with no need for the full game runtime.
relay: prepare-patched-deps
    cargo build --locked --release -p blockloom-net --bin blockloom-relay

# Headless check of an APK or AAB beside `web-smoke`: installs on a connected device
# or emulator, launches, and watches logcat for the world-built marker and a
# second frame marker, failing on any Rust panic. An AAB requires the serial.
android-smoke $apk $app $device="": _android-shell
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/android-export.py smoke

test: prepare-patched-deps
    {{if os() == "linux" { "python3 scripts/prune-target.py --run" } else if os() == "windows" { "python scripts/prune-target.py --run" } else { "" }}} cargo test --workspace

# End-to-end flows through the shell: create, edit, undo, Play, Build, run the player.
# Needs a display (xvfb-run works) and a built shell and runtime.
smoke *args:
    cargo build -p blockloom-app --bin blockloom-shell -p blockloom-runtime --bin blockloom-runtime --bin blockloom-server
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/smoke.py {{args}}

# The playable corpus: each project built, played to a fixed tick and compared
# with tests/corpus/ (`--bless` writes new snapshots, `--project NAME=FOLDER` adds one).
corpus *args:
    cargo build -p blockloom-app --bin blockloom-shell -p blockloom-runtime --bin blockloom-runtime
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/corpus.py {{args}}

# Create editable portal scenes in a new directory and play the matching native packs.
portal-lab out: (_portal-lab (absolute_path(out)))

_portal-lab $BLOCKLOOM_PORTAL_FIXTURES: prepare-patched-deps
    cargo run --locked -p blockloom-core --example portal_lab
    cargo build --locked -p blockloom-runtime --bin blockloom-runtime
    cargo test --locked -p blockloom-runtime --lib portal_lab -- --ignored --test-threads=1
    just prune-target

# Make an editable curtain project and verify the packed game in the fixed schedule.
cloth-lab out: (_cloth-lab (absolute_path(out)))

_cloth-lab $BLOCKLOOM_CLOTH_FIXTURES: prepare-patched-deps
    cargo run --locked -p blockloom-core --example cloth_lab
    cargo build --locked -p blockloom-runtime --bin blockloom-runtime
    cargo test --locked -p blockloom-runtime --lib canvas_test_plays -- --ignored --test-threads=1
    just prune-target

# Compare the playable straddled curtain to its doorless reference.
ribbon-lab out: (_ribbon-lab (absolute_path(out)))

_ribbon-lab $BLOCKLOOM_RIBBON_FIXTURES: prepare-patched-deps
    cargo run --locked -p blockloom-core --example ribbon_lab
    cargo build --locked -p blockloom-runtime --bin blockloom-runtime
    cargo test --locked -p blockloom-runtime --lib feed_press_and_return -- --ignored --test-threads=1
    just prune-target

# Load and unload the same sheet while the outlet translates and turns.
ribbon-shuttle out: (_ribbon-shuttle (absolute_path(out)))

_ribbon-shuttle $BLOCKLOOM_SHUTTLE_FIXTURES: prepare-patched-deps
    cargo run --locked -p blockloom-core --example ribbon_lab -- "$BLOCKLOOM_SHUTTLE_FIXTURES" --moving
    cargo build --locked -p blockloom-runtime --bin blockloom-runtime
    cargo test --locked -p blockloom-runtime --lib ribbon_shuttle_keeps -- --ignored --test-threads=1
    just prune-target

# Frame times of the templates on this machine's GPU, release build.
perf *args: build
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/perf.py {{args}}

# Build the built-in MCP stdio bridge. Enable Blockloom as MCP server from the
# editor's AI dialog; Quick connect fills in your client config.
mcp:
    cargo build --release -p blockloom-app --bin blockloom-mcp
    @echo 'Open Blockloom, choose AI, turn on Enable Blockloom as MCP server, then Quick connect or copy the config.'

# Build and install only the MCP stdio bridge beside the editor.
[linux]
mcp-install: prepare-patched-deps
    cargo build --release -p blockloom-app --bin blockloom-mcp
    sudo install -Dm0755 target/release/blockloom-mcp {{LIBDIR}}/blockloom-mcp

[windows]
mcp-install: prepare-patched-deps
    cargo build --release -p blockloom-app --bin blockloom-mcp
    python scripts/install-windows.py mcp-install

[macos]
mcp-install: prepare-patched-deps
    cargo build --release -p blockloom-app --bin blockloom-mcp
    @echo 'MCP bridge is in target/release/blockloom-mcp - point your client at it.'

clean:
    cargo clean

# Override the shared editor crates together.
blockstitch-local $checkout="../blockstitch":
    {{mkdir-cargo}}
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/blockstitch-local.py

blockstitch-published commit="": prepare-patched-deps
    {{rm-cargo-cfg}}
    {{ if os() == "windows" { 'if not "' + commit + '"=="" (node scripts/set-blockstitch-rev.js ' + commit + ')' } else { 'if [ -n "' + commit + '" ]; then node scripts/set-blockstitch-rev.js ' + commit + '; fi' } }}
    cargo fetch
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/run-bash.py blockloom-gpui/web/prepare-renderer.sh
    cargo fetch --manifest-path blockloom-gpui/web/Cargo.toml

[linux]
install:
    # The editor starts `blockloom-runtime` (and the plugin worker) from beside itself, so all live
    # in a private libdir with a symlink on the PATH.
    sudo install -Dm0755 {{TARGET}} {{LIBDIR}}/blockloom
    sudo install -Dm0755 target/release/blockloom-runtime {{LIBDIR}}/blockloom-runtime
    sudo install -Dm0755 target/release/blockloom-server {{LIBDIR}}/blockloom-server
    sudo install -Dm0755 target/release/blockloom-shell {{LIBDIR}}/blockloom-shell
    sudo install -Dm0644 scripts/play-internal.py {{LIBDIR}}/play-internal.py
    sudo install -Dm0644 scripts/android-export.py {{LIBDIR}}/android-export.py
    # Native plugins load in this worker when BLOCKLOOM_PLUGIN_ISOLATION is set.
    sudo install -Dm0755 target/release/blockloom-plugin-worker {{LIBDIR}}/blockloom-plugin-worker
    # The AI dialog launches this stdio bridge beside the editor.
    sudo install -Dm0755 target/release/blockloom-mcp {{LIBDIR}}/blockloom-mcp
    sudo ln -sf {{LIBDIR}}/blockloom /usr/bin/blockloom
    sudo install -Dm0644 res/blockloom.desktop /usr/share/applications/com.blockworked.Blockloom.desktop
    sudo install -Dm0644 res/icons/blockloom.png /usr/share/icons/hicolor/256x256/apps/blockloom.png
    # Staged players a built game ships, beside the editor where the exporter
    # looks for them (see `just player` / `just web-player`).
    if [ -d target/release/players ]; then sudo mkdir -p {{LIBDIR}}/players && sudo cp -a target/release/players/. {{LIBDIR}}/players/; fi

[linux]
uninstall:
    sudo rm -rf {{LIBDIR}}
    sudo rm -f /usr/bin/blockloom /usr/share/applications/com.blockworked.Blockloom.desktop /usr/share/applications/blockloom.desktop /usr/share/icons/hicolor/256x256/apps/blockloom.png

# Install the editor, runtime and staged players for the current Windows
# user, with a Start Menu shortcut and a PATH entry. No admin rights needed.
[windows]
install:
    python scripts/install-windows.py install

[windows]
uninstall:
    python scripts/install-windows.py uninstall

# Reinstall the editor and runtime, keeping the already staged game players.
[linux]
replace-fast: build install

# Reuse the workspace runtime as the native player without another build.
[linux]
_stage-release-player:
    {{mkdir-players}}
    cp target/release/blockloom-runtime "{{players-dir}}/"

[windows]
_stage-release-player:
    {{mkdir-players}}
    copy /Y target\release\blockloom-runtime.exe "{{players-dir}}\"

[macos]
_stage-release-player:
    {{mkdir-players}}
    cp target/release/blockloom-runtime "{{players-dir}}/"

# Build the editor and web player concurrently, then reinstall on success.
# The optional jobs argument sets each build's Cargo job limit.
replace jobs="": prepare-patched-deps
    {{if os() == "windows" { "python" } else { "python3" }}} scripts/replace.py {{jobs}}

# Build the optional Four space component and its editor panel for this host.
four-space-plugin: prepare-patched-deps
    cargo build --locked -p blockloom-app --bin blockloom-shell
    cargo build --locked --release -p blockloom-four-space
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/four-space/package.py --local
    just prune-target

# Create editable 4D projects in a new folder. Add --level Blank to start empty.
four-space-samples out *args: four-space-plugin
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/four-space/samples/build.py "{{out}}" {{args}}

# Package the optional room surface blocks for a project's own player.
meta-room-plugin:
    rm -rf target/plugins/com.blockworked.meta-room
    mkdir -p target/plugins/com.blockworked.meta-room/engine
    cp plugins/meta-room/plugin.json plugins/meta-room/README.md LICENSE target/plugins/com.blockworked.meta-room/
    cp -r plugins/meta-room/schemas target/plugins/com.blockworked.meta-room/
    cp -r plugins/meta-room/engine/Cargo.toml plugins/meta-room/engine/src target/plugins/com.blockworked.meta-room/engine/
    cargo run --locked -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-seal path=target/plugins/com.blockworked.meta-room'

# Build a local ZIP for installation from the Plugins panel.
meta-room-plugin-archive: meta-room-plugin
    rm -rf target/plugins/meta-room-registry
    cargo run --locked -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-publish path=target/plugins/com.blockworked.meta-room registry=target/plugins/meta-room-registry'

# Stage and seal the voxel plugin (com.blockworked.voxel, engine tier) into
# target/plugins: the package plus its crate's sources, which a project
# runtime builds and links.
voxel-plugin:
    rm -rf target/plugins/com.blockworked.voxel
    mkdir -p target/plugins
    cp -r plugins/voxel/package/. target/plugins/com.blockworked.voxel/
    cp LICENSE target/plugins/com.blockworked.voxel/LICENSE
    cp -r plugins/voxel/src target/plugins/com.blockworked.voxel/engine/src
    cargo run -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-seal path=target/plugins/com.blockworked.voxel'

# Stage, seal and pack the voxel plugin into a folder registry at
# target/plugins/voxel-registry, ready to upload to the plugin catalog.
voxel-plugin-archive: voxel-plugin
    rm -rf target/plugins/voxel-registry
    cargo run -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-publish path=target/plugins/com.blockworked.voxel registry=target/plugins/voxel-registry'

# Build, stage and seal the relativity plugin into
# target/plugins/com.blockworked.relativity, where its samples look for it.
relativity-plugin:
    rustup target add wasm32-unknown-unknown
    cargo build --release -p blockloom-relativity --target wasm32-unknown-unknown
    rm -rf target/plugins/com.blockworked.relativity
    mkdir -p target/plugins/com.blockworked.relativity/portable
    cp -r plugins/relativity/package/. target/plugins/com.blockworked.relativity/
    cp LICENSE target/plugins/com.blockworked.relativity/LICENSE
    cp target/wasm32-unknown-unknown/release/blockloom_relativity.wasm target/plugins/com.blockworked.relativity/portable/relativity.wasm
    cargo run -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-seal path=target/plugins/com.blockworked.relativity'

# Make the relativity samples as projects in `folder`, which must not hold
# them yet: the observatory, its plain-blocks twin and the two flights.
relativity-samples folder: relativity-plugin
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/relativity/samples/observatory/setup.py '{{folder}}'
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/relativity/samples/authored/setup.py '{{folder}}'
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/relativity/samples/voyage/setup.py '{{folder}}'
    {{if os() == "windows" { "python" } else { "python3" }}} plugins/relativity/samples/freefall/setup.py '{{folder}}'

# The SDK example plugin (com.example.tally) as a sealed portable package in
# target/plugins/, ready for `plugin-install source=path:...`.
example-plugin:
    rustup target add wasm32-unknown-unknown
    cargo build --release -p blockloom-example-tally --target wasm32-unknown-unknown
    rm -rf target/plugins/com.example.tally
    mkdir -p target/plugins/com.example.tally/portable
    cp -r plugins/examples/tally/package/. target/plugins/com.example.tally/
    cp target/wasm32-unknown-unknown/release/blockloom_example_tally.wasm target/plugins/com.example.tally/portable/tally.wasm
    cargo run -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-seal path=target/plugins/com.example.tally'
    cargo build --release -p blockloom-example-palette --target wasm32-unknown-unknown
    rm -rf target/plugins/com.example.palette
    mkdir -p target/plugins/com.example.palette/portable
    cp -r plugins/examples/palette/package/. target/plugins/com.example.palette/
    cp target/wasm32-unknown-unknown/release/blockloom_example_palette.wasm target/plugins/com.example.palette/portable/palette.wasm
    cargo run -p blockloom-app --bin blockloom-shell -- --no-state --eval 'plugin-seal path=target/plugins/com.example.palette'

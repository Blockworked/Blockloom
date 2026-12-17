#!/usr/bin/env bash
# Builds a Kotlin/Wasm guest into a component:
#   kotlin/build.sh [guest.kt] [out.wasm]     (defaults: ../templates/minimal.kt, minimal.wasm)
# Needs Gradle on JDK 17+ and wasm-tools. The WASI preview1 reactor adapter
# ships beside this script (wasmtime 49.0.2's, the host's version);
# $WASI_ADAPTER overrides it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src=$(realpath "${1:-$here/../templates/minimal.kt}")
out=$(realpath -m "${2:-minimal.wasm}")
adapter=${WASI_ADAPTER:-$here/wasi_snapshot_preview1.reactor.wasm}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$here"/settings.gradle.kts "$here"/build.gradle.kts "$work"/
mkdir -p "$work/src/wasmWasiMain/kotlin"
cp "$here"/src/wasmWasiMain/kotlin/Blockloom.kt "$work/src/wasmWasiMain/kotlin/"
cp "$src" "$work/src/wasmWasiMain/kotlin/Guest.kt"
(cd "$work" && gradle --no-daemon -q compileDevelopmentExecutableKotlinWasmWasi)
core=$work/build/compileSync/wasmWasi/main/developmentExecutable/kotlin/guest.wasm
wasm-tools component embed "$here/../wit" --world script "$core" -o "$work/embedded.wasm"
wasm-tools component new "$work/embedded.wasm" --adapt wasi_snapshot_preview1="$adapter" -o "$out"
echo "wrote $out"

#!/usr/bin/env bash
# Builds a C# guest (Mono on wasi-wasm) into a component:
#   csharp/build.sh [guest.cs] [out.wasm]     (defaults: ../templates/minimal.cs, minimal.wasm)
# Needs the .NET 10 SDK with the wasi-experimental workload, wasi-sdk 25 (exactly:
# WASI_SDK_PATH, default /opt/wasi-sdk) and wit-bindgen 0.40 on PATH.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src=$(realpath "${1:-$here/../templates/minimal.cs}")
out=$(realpath -m "${2:-minimal.wasm}")
export WASI_SDK_PATH=${WASI_SDK_PATH:-/opt/wasi-sdk}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$here"/global.json "$here"/guest.csproj "$here"/shim.c "$here"/Blockloom.cs "$work"/
wit-bindgen c "$here/../wit" --world script --out-dir "$work/gen"
# wasi-sdk 25's clang runs any wasm-opt on PATH over its output when
# optimizing, and binaryen's can't read the component it just linked, so a
# machine with binaryen installed would fail here. A wasm-opt that changes
# nothing goes first on PATH for the publish.
mkdir -p "$work/bin"
printf '#!/bin/sh\nexit 0\n' > "$work/bin/wasm-opt"
chmod +x "$work/bin/wasm-opt"
(cd "$work" && PATH="$work/bin:$PATH" dotnet publish -c Release -p:GuestSource="$src" -v q)
cp "$work"/obj/Release/net10.0/wasi-wasm/wasm/for-publish/guest.wasm "$out"
echo "wrote $out"

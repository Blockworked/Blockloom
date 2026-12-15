#!/usr/bin/env bash
# Build each workspace with its own toolchain. The backend looks beside the editor.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
just prepare-patched-deps
cargo --config 'profile.dev.package."*".opt-level=0' build --locked -p blockloom-runtime --bin blockloom-runtime --target-dir target
cd blockloom-gpui
cargo build --locked --target-dir target
runtime=target/debug/blockloom-runtime
if [[ ! -e "$runtime" && ! -L "$runtime" ]]; then
    ln -s ../../../target/debug/blockloom-runtime "$runtime"
elif [[ ! "$runtime" -ef ../target/debug/blockloom-runtime ]]; then
    echo "Another runtime is staged at $PWD/$runtime: move it aside and run again" >&2
    exit 1
fi
if [[ ${1:-} == --build-only ]]; then exit 0; fi
exec target/debug/blockloom-gpui "$@"

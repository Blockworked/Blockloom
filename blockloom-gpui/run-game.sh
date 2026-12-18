#!/usr/bin/env bash
# Build the GPUI editor, Hub and matching child processes in the main workspace.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
just prepare-patched-deps
python3 scripts/prune-target.py --run cargo build --locked \
    -p blockloom -p blockloom-hub -p blockloom-runtime -p blockloom-plugin-host
if [[ ${1:-} == --build-only ]]; then exit 0; fi
exec "${CARGO_TARGET_DIR:-target}/debug/blockloom" "$@"

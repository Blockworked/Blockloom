#!/usr/bin/env bash
# Compatibility entry point for scripts that call this directly.
set -euo pipefail
exec just android-smoke "${1:?usage: android-smoke.sh <apk> <applicationId> [serial]}" "$2" "${3:-}"

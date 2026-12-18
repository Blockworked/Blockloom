#!/usr/bin/env bash
# Stage only the editor module and its matching glue. No project or player assets.
set -euo pipefail
cd "$(dirname "$0")"
workspace=$(cd ../../.. && pwd)
dest="${LOOM_PUBLIC_DIR:-$workspace/blockworked.com/apps/loom/public}"
test -f "$dest/browser.js" || { echo "Missing browser host: set LOOM_PUBLIC_DIR to apps/loom/public" >&2; exit 1; }
test "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.128" || {
    echo "Wrong wasm-bindgen: install wasm-bindgen-cli 0.2.128" >&2
    exit 1
}

export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"

(
    flock 9
    bash prepare-renderer.sh
    export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="${CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
    cargo build --release --locked --workspace --target wasm32-unknown-unknown
) 9>/tmp/blockworked-gpui-cargo.lock
stage=$(mktemp -d "$CARGO_TARGET_DIR/loom.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
for module in blockloom_web blockloom_collab_web; do
    RAYON_NUM_THREADS=2 wasm-bindgen --target web --no-typescript --out-dir "$stage" \
        "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/$module.wasm"
done
gzip -nc "$stage/blockloom_web_bg.wasm" > "$stage/blockloom_web.bin"
# Co-editing (Loro) loads only when someone shares or joins: web/src/coedit.rs.
mv "$stage/blockloom_collab_web.js" "$stage/blockloom_collab.js"
gzip -nc "$stage/blockloom_collab_web_bg.wasm" > "$stage/blockloom_collab.bin"
if (( $(wc -c < "$stage/blockloom_web.bin") > 25*1024*1024 )); then
    echo "Editor exceeds the Workers asset limit: reduce the compressed module below 25 MiB" >&2
    exit 1
fi
if (( $(wc -c < "$stage/blockloom_collab.bin") > 25*1024*1024 )); then
    echo "Co-editing module exceeds the Workers asset limit: reduce it below 25 MiB" >&2
    exit 1
fi
cp "$stage"/blockloom_web.{js,bin} "$stage"/blockloom_collab.{js,bin} "$dest/"
cp -r "$stage/snippets" "$dest/"
du -h "$dest"/blockloom_web.{js,bin} "$dest"/blockloom_collab.{js,bin}

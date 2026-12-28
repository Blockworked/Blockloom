#!/usr/bin/env bash
# Patch a private copy of the pinned renderer, never Cargo's shared checkout.
set -euo pipefail
cd "$(dirname "$0")"
rev=$(sed -n 's/^gpui = .*rev = "\([a-f0-9]*\)".*/\1/p' Cargo.toml | sort -u)
[[ ${#rev} == 40 ]]
url=https://github.com/zed-industries/gpui
root=.patched-deps
stamp="$rev $(sha256sum webgpu.patch prepare-renderer.sh)"
if [[ -f $root/gpui/.stamp && $(cat "$root/gpui/.stamp") == "$stamp" ]]; then
    exit 0
fi
mkdir -p "$root"
stage=$(mktemp -d "$root/render.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
for repo in "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/gpui-*/"${rev:0:7}" "$root/upstream.git"; do
    if git -C "$repo" cat-file -e "$rev^{commit}" 2>/dev/null; then
        break
    fi
done
if ! git -C "$repo" cat-file -e "$rev^{commit}" 2>/dev/null; then
    git init --bare -q "$repo"
    git -C "$repo" fetch --depth=1 "$url" "$rev"
fi
git -C "$repo" archive "$rev" Cargo.toml crates/gpui_renderer_wgpu | tar -x -C "$stage"
# Keep GPUI types identical across the renderer, platform and host.
sed -i -E -e '/^members = \[/,/^\]/c members = ["crates/gpui_renderer_wgpu"]' \
    -e "s|path = \"crates/(gpui(_util)?)\"|git = \"$url\", rev = \"$rev\"|" "$stage/Cargo.toml"
sed -i '/^\[package\]/a workspace = "../.."' "$stage/crates/gpui_renderer_wgpu/Cargo.toml"
sed -i '/^\[dev-dependencies\]/,$d' "$stage/crates/gpui_renderer_wgpu/Cargo.toml"
patch -d "$stage" -p1 --fuzz=0 < webgpu.patch
printf '%s\n' "$stamp" > "$stage/.stamp"
rm -rf "$root/gpui"
mv "$stage" "$root/gpui"

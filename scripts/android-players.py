#!/usr/bin/env python3
"""Produce one downloadable set of stock Android players for all desktop editors."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib
import zipfile

TRIPLES = ("aarch64-linux-android", "x86_64-linux-android")
VARIANTS = {"offline": "plugins,xr", "multiplayer": "plugins,xr,multiplayer"}
LIBRARY = "libblockloom_runtime.so"


def environment(ndk, target):
    if not (ndk / "build/cmake/android.toolchain.cmake").is_file():
        raise ValueError("NDK toolchain missing: point --ndk at the installed NDK")
    host = {"linux": "linux-x86_64", "darwin": "darwin-x86_64", "win32": "windows-x86_64"}[sys.platform]
    tools = ndk.resolve() / "toolchains/llvm/prebuilt" / host / "bin"
    suffix = ".cmd" if os.name == "nt" else ""
    cc = str(tools / f"{target}29-clang")
    row = target.replace("-", "_")
    return {
        "ANDROID_NDK_HOME": str(ndk.resolve()),
        "CARGO_INCREMENTAL": "0",
        f"CC_{row}": cc + suffix,
        f"CXX_{row}": cc + "++" + suffix,
        f"AR_{row}": str(tools / ("llvm-ar.exe" if os.name == "nt" else "llvm-ar")),
        f"CARGO_TARGET_{row.upper()}_LINKER": cc + suffix,
        f"CARGO_TARGET_{row.upper()}_RUSTFLAGS": "-Clink-arg=-Wl,-z,max-page-size=16384",
    }


def build(ndk, target_dir, target, features):
    env = os.environ.copy()
    env.update(environment(ndk, target))
    for name in ("BLOCKLOOM_ANDROID_KEY_PASS", "BLOCKLOOM_ANDROID_STORE_PASS", "BLOCKLOOM_PLAY_ACCESS_TOKEN"):
        env.pop(name, None)
    subprocess.run(["cargo", "rustc", "--locked", "--release", "-p", "blockloom-runtime",
                    "--lib", "--target", target, "--no-default-features", "--features",
                    features, "--", "-Cstrip=none", "-Clink-arg=-Wl,--build-id=sha1",
                    "-Clink-arg=-Wl,-z,max-page-size=16384"],
                   env=env, check=True)
    return target_dir / target / "release" / LIBRARY


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def package(directory, version, resolve):
    directory.mkdir(exist_ok=True, parents=True)
    players = {}
    archive = directory / f"blockloom-android-players-{version}.zip"
    scratch = archive.with_suffix(".part")
    try:
        with zipfile.ZipFile(scratch, "w", zipfile.ZIP_DEFLATED, compresslevel=3) as out:
            for target in TRIPLES:
                for variant, features in VARIANTS.items():
                    name = f"{target}/{variant}/{LIBRARY}"
                    path = resolve(target, features)
                    players[name] = digest(path)
                    out.write(path, name)
        scratch.replace(archive)
    finally:
        scratch.unlink(missing_ok=True)
    index = {"version": version, "size": archive.stat().st_size,
             "sha256": digest(archive), "players": players}
    (directory / "android-players.json").write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")
    return index


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ndk", type=Path, default=os.environ.get("ANDROID_NDK_HOME"))
    parser.add_argument("--output", type=Path, default=Path("android-players"))
    args = parser.parse_args()
    if not args.ndk:
        parser.error("Missing NDK: set ANDROID_NDK_HOME or pass --ndk")
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    version = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    index = package(args.output, version,
                    lambda target, features: build(args.ndk, target_dir, target, features))
    print(f"Built {len(index['players'])} players in {args.output}")


if __name__ == "__main__":
    main()

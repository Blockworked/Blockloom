#!/usr/bin/env python3
"""Build the export shell, check the Android players or package their libraries."""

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


def child_env():
    env = os.environ.copy()
    for name in ("BLOCKLOOM_ANDROID_KEY_PASS", "BLOCKLOOM_ANDROID_STORE_PASS", "BLOCKLOOM_PLAY_ACCESS_TOKEN"):
        env.pop(name, None)
    return env


def build_shell(target_dir):
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "blockloom-app",
                    "--bin", "blockloom-shell"], env=child_env(), check=True)
    return target_dir / "release" / ("blockloom-shell.exe" if os.name == "nt" else "blockloom-shell")


def editor_ndk(target_dir):
    shell = build_shell(target_dir)
    reply = json.loads(subprocess.check_output([shell, "--eval", "android-status", "--no-state"], env=child_env()))
    path = (reply.get("result") or {}).get("ndk_path")
    if not path:
        raise ValueError("No configured NDK: select one in App settings or pass --ndk")
    return Path(path)


def environment(ndk, target):
    if not (ndk / "build/cmake/android.toolchain.cmake").is_file():
        raise ValueError("NDK toolchain missing: point --ndk at the installed NDK")
    host = {"linux": "linux-x86_64", "darwin": "darwin-x86_64", "win32": "windows-x86_64"}[sys.platform]
    tools = ndk.resolve() / "toolchains/llvm/prebuilt" / host / "bin"
    windows = sys.platform == "win32"
    suffix = ".exe" if windows else ""
    linker = str(tools / f"{target}29-clang") + (".cmd" if windows else "")
    row = target.replace("-", "_")
    env = child_env()
    # Windows uppercases os.environ keys. Keep one spelling in the plain child dictionary.
    if windows:
        for prefix in ("CC", "CXX", "AR", "CFLAGS", "CXXFLAGS"):
            key = f"{prefix}_{row}"
            if key.upper() in env:
                env[key] = env.pop(key.upper())
    for key in (f"CFLAGS_{row}", f"CXXFLAGS_{row}"):
        env[key] = f"{env.get(key, '')} --target={target}29".lstrip()
    # The NDK CMake toolchain selects clang. Using a wrapper here resets its cache on reconfigure.
    return {
        **env,
        "ANDROID_NDK_HOME": str(ndk.resolve()),
        "CARGO_INCREMENTAL": "0",
        f"CC_{row}": str(tools / f"clang{suffix}"),
        f"CXX_{row}": str(tools / f"clang++{suffix}"),
        f"AR_{row}": str(tools / f"llvm-ar{suffix}"),
        f"CARGO_TARGET_{row.upper()}_LINKER": linker,
        f"CARGO_TARGET_{row.upper()}_RUSTFLAGS": "-Clink-arg=-Wl,-z,max-page-size=16384",
    }


def player_args(target, features):
    return ["--locked", "-p", "blockloom-runtime", "--lib", "--target", target,
            "--no-default-features", "--features", features]


def check(ndk):
    for target in TRIPLES:
        env = environment(ndk, target)
        for features in VARIANTS.values():
            subprocess.run(["cargo", "check", *player_args(target, features)], env=env, check=True)
        if target == "aarch64-linux-android":
            subprocess.run(["cargo", "check", "--locked", "-p", "blockloom-meta-room",
                            "--target", target], env=env, check=True)


def build(ndk, target_dir, target, features):
    subprocess.run(["cargo", "rustc", "--release", *player_args(target, features),
                    "--", "-Cstrip=none", "-Clink-arg=-Wl,--build-id=sha1",
                    "-Clink-arg=-Wl,-z,max-page-size=16384"],
                   env=environment(ndk, target), check=True)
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


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ndk", type=Path)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--check", action="store_true", help="Typecheck all variants without linking or packaging")
    action.add_argument("--build-shell", action="store_true", help="Build the export shell only")
    parser.add_argument("--output", type=Path, default=Path("android-players"))
    args = parser.parse_args(argv)
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    if args.build_shell:
        build_shell(target_dir)
        return
    ndk = (args.ndk or os.environ.get("BLOCKLOOM_ANDROID_PLAYERS_NDK")
           or os.environ.get("BLOCKLOOM_HUB_ANDROID_NDK") or os.environ.get("ANDROID_NDK_HOME"))
    ndk = Path(ndk) if ndk else editor_ndk(target_dir)
    if args.check:
        check(ndk)
        return
    version = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    index = package(args.output, version,
                    lambda target, features: build(ndk, target_dir, target, features))
    print(f"Built {len(index['players'])} players in {args.output}")


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        sys.exit(str(error))
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Android build failed ({error}): check the toolchain and build log")

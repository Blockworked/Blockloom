#!/usr/bin/env python3
"""Make what another computer needs to build Blockloom games for this one.

`pack` makes this desktop's export platform: its player, Rust's standard
library for it and stand-ins for its system libraries. `engine` makes the
second part, the compiled engine that links a project's engine plugins for
another desktop, on this kind of computer. blockloom-core/src/export.rs says
how the editor uses them.
"""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from urllib.parse import quote
import urllib.request
import zipfile

import cross_tools
import hub
import hub_download
import link_stubs

# Scripts are compiled for this Rust target on each desktop's behalf.
RUST_TARGETS = {
    "x86_64-pc-windows-msvc": "x86_64-pc-windows-gnullvm",
    "x86_64-unknown-linux-gnu": "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin": "aarch64-apple-darwin",
}
# Linux libraries the engine links, which only a machine with them can stand in for.
LINUX_LIBRARIES = {"libasound.so.2": "libasound.so", "libudev.so.1": "libudev.so"}
SUFFIX = ".exe" if os.name == "nt" else ""


def rustc(*arguments):
    return subprocess.check_output(["rustc", *arguments], text=True).strip()


def rust_mingw(version, target, destination):
    """Unpacks Rust's own MinGW runtime for `target`, checked against the
    release manifest."""
    channel = f"https://static.rust-lang.org/dist/channel-rust-{version}.toml"
    with urllib.request.urlopen(channel) as stream:
        found = tomllib.loads(stream.read().decode())["pkg"]["rust-mingw"]["target"][target]
    with urllib.request.urlopen(hub_download.secure_url(found["xz_url"])) as stream:
        data = stream.read()
    if hashlib.sha256(data).hexdigest() != found["xz_hash"]:
        raise ValueError(f"{found['xz_url']} doesn't match its release checksum")
    archive = destination.with_suffix(".tar.xz")
    archive.write_bytes(data)
    with tarfile.open(archive) as bundle:
        bundle.extractall(destination, filter="data")
    return next(destination.glob(f"*/rust-mingw/lib/rustlib/{target}/lib/self-contained"))


def rust_libraries(target):
    libraries = Path(rustc("--print", "sysroot")) / "lib/rustlib" / target / "lib"
    if not list(libraries.glob("libstd-*.rlib")):
        raise ValueError(f"Rust's standard library for {target} isn't here: run rustup target add {target}")
    return libraries


def stage(player, directory, shell, work, desktop):
    """Lays out the export platform of `desktop` in `directory`."""
    target = RUST_TARGETS[desktop]
    if "linux" in target and sys.platform != "linux":
        raise ValueError("Linux's libraries can only be stood in for on Linux: run this there")
    (directory / "player").mkdir(parents=True)
    name = "blockloom-runtime" + (".exe" if "windows" in desktop else "")
    shutil.copy2(player, directory / "player" / name)
    libraries = directory / "sysroot/lib/rustlib" / target / "lib"
    libraries.mkdir(parents=True)
    source = rust_libraries(target)
    for file in source.iterdir():
        # A library's metadata is in the file beside it. The compiler's own
        # test harness is never linked into a game.
        if file.suffix in (".rlib", ".rmeta") and not file.name.startswith(("libtest-", "libgetopts-")):
            shutil.copy2(file, libraries)
    linking = libraries / "self-contained"
    if (source / "self-contained").is_dir():
        shutil.copytree(source / "self-contained", linking)
    linking.mkdir(exist_ok=True)
    if "windows" in target:
        for file in rust_mingw(rustc("--version").split()[1], target, work / "rust-mingw").iterdir():
            shutil.copy2(file, linking)
    elif "linux" in target:
        link_stubs.linux_stubs(linking, work)
        for name, stub in LINUX_LIBRARIES.items():
            link_stubs.elf_stub(link_stubs.installed(name), linking / stub, work)
    else:
        link_stubs.macos_stubs(libraries, linking, "arm64")
    licenses = Path(rustc("--print", "sysroot")) / "share/doc/rust"
    (directory / "licenses/rust").mkdir(parents=True)
    for file in licenses.iterdir() if licenses.is_dir() else ():
        if file.is_file():
            shutil.copy2(file, directory / "licenses/rust")
    subprocess.check_call([str(shell), "--no-state", "--eval",
                           f'export-manifest out="{directory.as_posix()}" target="{desktop}"'])


def describe(archive, version, target, repo, host=None):
    """The release catalog's entry for one of these ZIPs."""
    with zipfile.ZipFile(archive) as bundle:
        unpacked = sum(entry.file_size for entry in bundle.infolist())
    checksum = hashlib.sha256()
    with archive.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            checksum.update(chunk)
    entry = {"version": version, "target": target, "asset": archive.name, "format": "zip",
             "size": archive.stat().st_size, "unpacked_size": unpacked, "sha256": checksum.hexdigest(),
             "url": f"https://github.com/{repo}/releases/download/{quote(version, safe='')}/{archive.name}"}
    if host:
        entry["host"] = host
    return entry


def pack_zip(directory, archive):
    archive.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6,
                         strict_timestamps=False) as bundle:
        for file in sorted(directory.rglob("*")):
            if file.is_file():
                bundle.write(file, file.relative_to(directory).as_posix())
    if archive.stat().st_size >= 2 * 1024**3:
        raise ValueError(f"{archive.name} exceeds GitHub's 2 GiB per-file limit")


def finish(directory, output, name, version, target, repo, host=None):
    archive = output / f"{name}.zip"
    pack_zip(directory, archive)
    hub.write_json(output / f"catalog-{name}.json",
                   {"schema": 1, "releases": [], "platforms": [describe(archive, version, target, repo, host)]})
    print(f"{archive} ({archive.stat().st_size / 1024**2:.0f} MiB)")
    return archive


def player_in(build):
    """The optimized player `just player` staged, or else the editor's own."""
    name = "blockloom-runtime" + SUFFIX
    staged = build / "players" / hub.host_target() / name
    return staged if staged.is_file() else build / name


def pack(output, version, repo, shell, player, target=None):
    target = target or hub.host_target()
    with tempfile.TemporaryDirectory(prefix="blockloom-export-") as temporary:
        directory = Path(temporary) / "platform"
        stage(player, directory, shell, Path(temporary), target)
        return finish(directory, output, f"blockloom-export-{version}-{target}", version, target, repo)


def zig_program():
    import ziglang
    return Path(ziglang.__file__).parent / ("zig" + SUFFIX)


@contextmanager
def short_folder():
    """A temporary folder to build an engine in. On Windows it is at the
    drive's root: Microsoft's linker, which links the build scripts, can't
    open a path past 260 characters, and Cargo adds over 200 of its own."""
    drive = Path.cwd().anchor if os.name == "nt" else None
    with tempfile.TemporaryDirectory(prefix="bl", dir=drive) as folder:
        yield Path(folder)


def engine(platform, output, version, repo, shell, kit=None):
    """Builds the engine for the export platform ZIP or folder `platform`."""
    host = hub.host_target()
    zig = zig_program()
    with short_folder() as work:
        if platform.is_file():
            with zipfile.ZipFile(platform) as bundle:
                bundle.extractall(work / "platform")
            platform = work / "platform"
        manifest = json.loads((platform / "export.json").read_text())
        target = manifest["target"]
        if target == host or "apple" in target:
            raise ValueError(f"An engine for {target} can't be built on {host}: build it on that desktop")
        # Checked here, since Cargo's own message names no fix.
        rust_libraries(manifest["rust_target"])
        out = kit or work / "kit"
        flags = cross_tools.native_libraries(manifest["rust_target"], zig, out / "native", work)
        (out / "native/flags.json").write_text(json.dumps(flags))
        env = {**os.environ, **cross_tools.environment(manifest["rust_target"], zig, work / "tools")}
        subprocess.check_call([str(shell), "--no-state", "--eval",
                               f'engine-kit out="{out.as_posix()}" source="{Path.cwd().as_posix()}" '
                               f'platform="{platform.resolve().as_posix()}"'], env=env)
        if kit:
            return kit
        directory = work / "package"
        (directory / "engine").mkdir(parents=True)
        shutil.move(out, directory / "engine" / host)
        name = f"blockloom-export-engine-{version}-{target}-on-{host}"
        return finish(directory, output, name, version, target, repo, host)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path("artifacts"))
    parser.add_argument("--repo", default="Blockworked/Blockloom")
    parser.add_argument("--build", type=Path, default=Path("target/release"),
                        help="the folder with the built editor in it")
    parts = parser.add_subparsers(dest="part", required=True)
    packed = parts.add_parser("pack", help="this desktop's export platform")
    packed.add_argument("--target", choices=RUST_TARGETS, help="another desktop's instead, with --player")
    packed.add_argument("--player", type=Path, help="that desktop's player")
    linked = parts.add_parser("engine", help="the engine for another desktop, linked on this one")
    linked.add_argument("platform", type=Path, help="that desktop's export platform, a ZIP or a folder")
    linked.add_argument("--kit", type=Path, help="leave it in this folder instead of a ZIP")
    args = parser.parse_args()
    version = hub_download.version(tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"])
    shell = (args.build / ("blockloom-shell" + SUFFIX)).resolve()
    if args.part == "pack":
        if args.target and not args.player:
            parser.error("--target needs that desktop's --player")
        pack(args.output, version, args.repo, shell, args.player or player_in(args.build), args.target)
    else:
        engine(args.platform, args.output, version, args.repo, shell, args.kit)


if __name__ == "__main__":
    sys.exit(main())

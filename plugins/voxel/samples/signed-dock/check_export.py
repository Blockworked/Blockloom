#!/usr/bin/env python3
"""Compare a VOXEL sample project and package with a desktop build or Android APK."""

import argparse
import hashlib
import json
import mmap
from pathlib import Path, PurePosixPath
import struct
import subprocess
import tempfile
from zipfile import ZipFile

PLUGIN = "com.blockworked.voxel"


def require(ok, detail):
    if not ok:
        raise ValueError(f"{detail}: rebuild from the same saved project and plugin lock")


def sha(stream):
    digest = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
    return digest.hexdigest()


def child(root, name):
    relative = PurePosixPath(name)
    require(not relative.is_absolute() and ".." not in relative.parts and "\\" not in str(name)
            and ":" not in str(name), f"Unexpected path {name}")
    path = (root / relative).resolve()
    require(root.resolve() in path.parents, f"File outside project {name}")
    return path


def verify_game(project, read):
    saved = json.loads((project / "project.blockloom").read_bytes())
    lock = json.loads((project / "plugins.lock").read_bytes())
    package, = [p for p in lock["packages"] if p["id"] == PLUGIN]
    game = json.loads(read("game.pack"))
    exported = game["project"]
    for key in ("id", "name", "plugin_resources"):
        require(exported[key] == saved[key], f"Different {key}")
    require(exported.get("physics") == saved.get("physics"), "Different physics")
    require(exported["settings"]["input"] == saved["settings"]["input"], "Different controls")
    scenes = {scene["id"]: scene["actors"] for scene in exported["scenes"]}
    require(len(scenes) == len(saved["scenes"]), "Wrong scene count")
    for scene in saved["scenes"]:
        source = json.loads(child(project, scene["path"]).read_bytes())
        require(scenes.get(scene["id"]) == source["actors"], f"Different actors in {scene['name']}")
    plugin, = [p for p in game["plugins"] if p["id"] == PLUGIN]
    for key in ("version", "hash"):
        require(plugin[key] == package[key], f"Wrong plugin {key}")
    root = PurePosixPath("plugins") / PLUGIN
    require(plugin["tier"] == "adapter" and plugin["dir"] == str(root), "Missing engine adapter")
    require("schemas/voxel.json" in plugin["files"], "Missing VOXEL blocks")
    manifest = json.loads(child(project, root / "plugin.json").read_bytes())
    for entry, digest in manifest["files"].items():
        with child(project / root, entry).open("rb") as source:
            require(sha(source) == digest, f"Unsealed package file {entry}")
    files = {root / item for item in [*plugin["files"], "plugin.json"]}
    files.update(PurePosixPath(p.relative_to(project)) for p in (project / "assets").rglob("*")
                 if p.is_file() and p.suffix not in (".blockscene", ".rs"))
    for name in sorted(files):
        saved_bytes = child(project, name).read_bytes()
        require(read(str(name)) == saved_bytes, f"Changed file {name}")
    return {"project": saved["name"], "plugin": plugin["hash"], "files": len(files)}


def library_digest(source, strip):
    if strip is None:
        with source.open("rb") as library:
            return sha(library)
    with tempfile.TemporaryDirectory(prefix="voxel-apk-") as work:
        output = Path(work) / source.name
        subprocess.run([strip, "--strip-unneeded", "-o", output, source], check=True)
        with output.open("rb") as library:
            return sha(library)


def scripts(project, target, read, strip=None):
    def library(stem):
        return f"{stem}.dll" if "windows" in target else f"lib{stem}.so"

    cache = PurePosixPath(".blockloom/build")
    if target.endswith("android"):
        cache /= target
    digests = {}
    names = {library(script.stem) for script in (project / "assets/scripts").glob("*.rs")}
    logic = library("blockloom_logic")
    if child(project, cache / logic).is_file():
        names.add(logic)
    for name in sorted(names):
        digest = library_digest(child(project, cache / name), strip)
        require(hashlib.sha256(read(name)).hexdigest() == digest, f"Script differs in {name}")
        digests[name] = digest
    return digests


def inspect_player(player, target):
    header = player.read(4096)
    if target == "x86_64-pc-windows-msvc":
        offset = int.from_bytes(header[60:64], "little")
        require(header[:2] == b"MZ" and header[offset:offset+6] == b"PE\0\0\x64\x86",
                "Expected a Windows x64 player")
    else:
        machine = 183 if target == "aarch64-linux-android" else 62
        require(header[:6] == b"\x7fELF\x02\x01" and int.from_bytes(header[18:20], "little") == machine,
                f"Expected a 64-bit {target} player")
    player.seek(0)
    return sha(player)


def windows_code(path, icon=None):
    # Windows rewrites the resource directory when Build installs the game icon.
    with path.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data:
        pe, = struct.unpack_from("<I", data, 60)
        require(data[pe:pe+6] == b"PE\0\0\x64\x86", "Expected an x64 PE image")
        count, = struct.unpack_from("<H", data, pe + 6)
        header, = struct.unpack_from("<H", data, pe + 20)
        entry, = struct.unpack_from("<I", data, pe + 40)
        code = []
        resources = b""
        for i in range(count):
            at = pe + 24 + header + 40 * i
            name, size, address, length, offset = struct.unpack_from("<8sIIII", data, at)
            flags, = struct.unpack_from("<I", data, at + 36)
            require(offset + length <= len(data), "Truncated Windows section")
            if flags & 0x20000000:
                digest = hashlib.sha256(memoryview(data)[offset:offset+length]).hexdigest()
                code.append((name, address, size, flags, digest))
            if name.rstrip(b"\0") == b".rsrc":
                resources = data[offset:offset+length]
        require(code and any(start <= entry < start + size for _, start, size, _, _ in code),
                "Missing Windows entry point")
        if icon is not None:
            ico = icon.read_bytes()
            reserved, kind, images = struct.unpack_from("<HHH", ico)
            require((reserved, kind) == (0, 1) and images, "Invalid game icon")
            for i in range(images):
                length, offset = struct.unpack_from("<II", ico, 14 + i * 16)
                require(length and offset + length <= len(ico) and ico[offset:offset+length] in resources,
                        "Missing game icon image in Windows resources")
        return entry, code


def verify_player(source, export, proof, strip=None):
    if proof["target"] == "x86_64-pc-windows-msvc":
        binary, = export.glob("*.exe")
        require(windows_code(source) == windows_code(binary, binary.with_suffix(".ico")),
                "Windows player code differs")
    else:
        require(library_digest(source, strip) == proof["player"], "Player digest differs")


def desktop(project, folder):
    target = (folder / ".blockloom-build").read_text().strip()
    if target == "x86_64-unknown-linux-gnu":
        player = folder / ".blockloom-player"
    elif target == "x86_64-pc-windows-msvc":
        player, = folder.glob("*.exe")
    else:
        raise ValueError(f"Unsupported build {target}: choose Windows x64, Linux x64 or an APK")
    result = verify_game(project, lambda name: child(folder / "game", name).read_bytes())
    result["scripts"] = scripts(project, target,
                                lambda name: child(folder / "game/.blockloom/build", name).read_bytes())
    with player.open("rb") as stream:
        return {**result, "target": target, "player": inspect_player(stream, target)}


def android(project, path, strip=None):
    with ZipFile(path) as apk:
        require(len(apk.namelist()) == len(set(apk.namelist())), "Duplicate APK entry")
        result = verify_game(project, lambda name: apk.read("assets/" + name))
        lib, = [n for n in apk.namelist() if n.endswith("/libblockloom_runtime.so")]
        targets = {"lib/x86_64/libblockloom_runtime.so": "x86_64-linux-android",
                   "lib/arm64-v8a/libblockloom_runtime.so": "aarch64-linux-android"}
        require(lib in targets, "Unexpected Android player location")
        target = targets[lib]
        result["scripts"] = scripts(project, target,
                                    lambda name: apk.read(str(PurePosixPath(lib).with_name(name))), strip)
        with apk.open(lib) as stream:
            return {**result, "target": target, "player": inspect_player(stream, target)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("export", type=Path, help="Desktop build directory or single-ABI APK")
    parser.add_argument("--player", type=Path, help="Compare the packaged player with this executable or .so")
    parser.add_argument("--llvm-strip", type=Path, help="Use the APK build's NDK llvm-strip on temporary copies")
    args = parser.parse_args()
    if args.export.is_dir():
        if args.llvm_strip:
            parser.error("Desktop builds ship the original libraries: omit --llvm-strip")
        result = desktop(args.project, args.export)
    else:
        result = android(args.project, args.export, args.llvm_strip)
    if args.player:
        verify_player(args.player, args.export, result, args.llvm_strip)
    print(json.dumps(result))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Package the GPUI editor, Hub, players and pinned Rust for a release catalog."""

import argparse
import hashlib
import importlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
from urllib.parse import quote
import zipfile

import hub
import hub_download
import hub_install
from hub_process import bundle_rust


def copy_tree(source, destination, symlinks=False):
    shutil.copytree(source, destination, dirs_exist_ok=True, symlinks=symlinks,
                    ignore=shutil.ignore_patterns("*.a", "*.lib", "*.o", "*.obj", "*.pdb", "*.prl", "*.debug"))


def stage_script_guest(source, destination):
    """Copy the script guest kit the editor builds non-Rust scripts with.

    `lang::guest_kit` looks for `script-guest/` beside the editor. Only the
    build scripts, bindings, WIT and templates go; the toolchains stay the
    user's own.
    """
    shutil.copytree(source, destination, dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns("target", ".gradle", "build", "node_modules",
                                                  "__pycache__", "*.wasm.tmp"))


def elf_type(path):
    """Return the ELF e_type of a file, or None if it has no ELF header."""
    with open(path, "rb") as stream:
        header = stream.read(20)
    if len(header) < 20 or header[:4] != b"\x7fELF":
        return None
    if header[5] == 1:
        order = "little"
    elif header[5] == 2:
        order = "big"
    else:
        return None
    return int.from_bytes(header[16:18], order)


def macho_filetypes(path):
    """Return the Mach-O filetype of each slice, or [] if not a Mach-O binary."""
    import struct
    with open(path, "rb") as stream:
        magic = stream.read(4)
        if magic in (b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"):
            count = stream.read(4)
            if len(count) < 4:
                return []
            arches = []
            for _ in range(struct.unpack(">I", count)[0]):
                entry = stream.read(20)
                if len(entry) < 20:
                    break
                _, _, offset, _, _ = struct.unpack(">5I", entry)
                arches.append(offset)
            types = []
            for offset in arches:
                stream.seek(offset)
                header = stream.read(16)
                if len(header) < 16:
                    continue
                kind = header[:4]
                rest = header[12:16]
                if kind in (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe"):
                    types.append(struct.unpack("<I", rest)[0])
                elif kind in (b"\xfe\xed\xfa\xcf", b"\xfe\xed\xfa\xce"):
                    types.append(struct.unpack(">I", rest)[0])
            return types
        if magic in (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe"):
            rest = stream.read(12)
            return [struct.unpack("<I", rest[8:12])[0]] if len(rest) == 12 else []
        if magic in (b"\xfe\xed\xfa\xcf", b"\xfe\xed\xfa\xce"):
            rest = stream.read(12)
            return [struct.unpack(">I", rest[8:12])[0]] if len(rest) == 12 else []
    return []


def macho_needs_rpath(path):
    """Check whether a Mach-O file is linked output, not a relocatable object."""
    types = macho_filetypes(path)
    return any(kind in (2, 6, 8) for kind in types)


def existing_rpaths(path):
    """List the LC_RPATH entries already present in a Mach-O binary."""
    output = subprocess.check_output(["otool", "-l", str(path)], text=True)
    found = []
    lines = output.splitlines()
    for index, line in enumerate(lines):
        if "cmd LC_RPATH" in line:
            for following in lines[index + 1:index + 5]:
                text = following.strip()
                if text.startswith("path "):
                    found.append(text.split()[1])
                    break
    return found


def framework_root(path, directory):
    """Return the outermost .framework bundle containing path, or None.

    Codesign refuses to sign a framework's inner binary on its own (the
    bundle format is ambiguous), so callers sign the bundle directory
    instead once its binaries are patched.
    """
    root = None
    for parent in Path(path).parents:
        try:
            parent.relative_to(directory)
        except ValueError:
            break
        if parent.suffix == ".framework":
            root = parent
    return root


ENTITLEMENTS = Path(__file__).with_name("macos-entitlements.plist")


def macos_sign(path):
    """codesign for one binary or framework: ad hoc, or with the Developer ID
    in BLOCKLOOM_MACOS_SIGN_IDENTITY under the hardened runtime."""
    identity = os.environ.get("BLOCKLOOM_MACOS_SIGN_IDENTITY", "")
    if not identity:
        return ["codesign", "--force", "--sign", "-", str(path)]
    # The editor loads native scripts and engine plugins.
    return ["codesign", "--force", "--timestamp", "--options", "runtime",
            "--entitlements", str(ENTITLEMENTS), "--sign", identity, str(path)]


def notarize(archive_path):
    """Submits a signed macOS archive to Apple when the notary key is set."""
    key, key_id, issuer = (os.environ.get(n, "") for n in
                           ("BLOCKLOOM_NOTARY_KEY", "BLOCKLOOM_NOTARY_KEY_ID", "BLOCKLOOM_NOTARY_ISSUER"))
    if sys.platform != "darwin" or not key:
        return
    if not (key_id and issuer):
        raise ValueError("BLOCKLOOM_NOTARY_KEY is set without BLOCKLOOM_NOTARY_KEY_ID and BLOCKLOOM_NOTARY_ISSUER: set all three, or none")
    subprocess.run(["xcrun", "notarytool", "submit", str(archive_path), "--key", key,
                    "--key-id", key_id, "--issuer", issuer, "--wait"], check=True)


def windows_sign(directory):
    """Authenticode-signs every .exe and .dll outside the bundled toolchain
    when BLOCKLOOM_WINDOWS_CERT names a .pfx (password in
    BLOCKLOOM_WINDOWS_CERT_PASSWORD)."""
    cert = os.environ.get("BLOCKLOOM_WINDOWS_CERT", "")
    if not _is_windows() or not cert:
        return []
    signtool = shutil.which("signtool")
    if not signtool:
        raise ValueError("BLOCKLOOM_WINDOWS_CERT is set but signtool isn't on PATH: install the Windows SDK's signing tools")
    files = sorted(f for f in directory.rglob("*")
                   if f.is_file() and f.suffix.lower() in (".exe", ".dll")
                   and f.relative_to(directory).parts[0] != "tools")
    command = [signtool, "sign", "/fd", "sha256", "/tr", "http://timestamp.digicert.com", "/td", "sha256",
               "/f", cert, "/p", os.environ.get("BLOCKLOOM_WINDOWS_CERT_PASSWORD", "")]
    # A batch at a time keeps the command line under Windows' limit.
    for start in range(0, len(files), 50):
        subprocess.run(command + [str(f) for f in files[start:start + 50]], check=True)
    return files


def _is_windows():
    """Platform switch for deployment, patched by tests to cover other hosts."""
    return os.name == "nt"


def deploy_qt(directory, qmake):
    def query(name):
        return Path(subprocess.check_output([qmake, "-query", name], text=True).strip())
    copy_tree(query("QT_INSTALL_PLUGINS"), directory / "plugins")
    copy_tree(query("QT_INSTALL_QML"), directory / "qml")
    libraries = query("QT_INSTALL_BINS" if _is_windows() else "QT_INSTALL_LIBS")
    if _is_windows():
        for file in libraries.glob("*.dll"):
            shutil.copy2(file, directory / file.name)
        subprocess.run([str(query("QT_INSTALL_BINS") / "windeployqt.exe"), "--release",
                        "--no-translations", str(directory / ("blockloom.exe" if (directory / "blockloom.exe").exists() else "blockloom-hub.exe"))], check=True)
    else:
        output = directory / "lib"
        output.mkdir()
        for file in libraries.iterdir():
            if file.name.endswith(".framework"):
                # Frameworks are macOS-only; keep their symlinked layout so
                # the copy stays a bundle codesign can identify.
                copy_tree(file, output / file.name, symlinks=True)
            elif ".so" in file.name or file.suffix == ".dylib":
                shutil.copy2(file, output / file.name)
        prepare_binaries(directory, libraries)
    (directory / "qt.conf").write_text("[Paths]\nPrefix=.\nLibraries=lib\nPlugins=plugins\nQmlImports=qml\n", encoding="utf-8")


def prepare_binaries(directory, libraries=None):
    """Set native library search paths and sign Mach-O outputs outside the toolchain."""
    output = directory / "lib"
    frameworks = set()
    for file in directory.rglob("*"):
        if not file.is_file() or file.is_symlink():
            continue
        # The bundled Rust toolchain is self-contained and its deep
        # binaries lack room for longer load commands, so leave it alone.
        try:
            top = file.relative_to(directory).parts[0]
        except (ValueError, IndexError):
            top = ""
        if top == "tools":
            continue
        with file.open("rb") as stream:
            magic = stream.read(4)
        relative = os.path.relpath(output, file.parent).replace(os.sep, "/")
        if sys.platform == "linux" and magic == b"\x7fELF":
            # Qt ships intermediate relocatable objects next to its QML
            # files; patchelf only handles executables and shared objects.
            if elf_type(file) not in (2, 3):
                continue
            subprocess.run(["patchelf", "--set-rpath", f"$ORIGIN:$ORIGIN/{relative}", str(file)], check=True)
        elif sys.platform == "darwin" and magic in (b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf", b"\xca\xfe\xba\xbe"):
            if not macho_needs_rpath(file):
                continue
            if libraries is None:
                subprocess.run(macos_sign(file), check=True)
                continue
            dependencies = subprocess.check_output(["otool", "-L", str(file)], text=True).splitlines()[1:]
            for line in dependencies:
                name = line.strip().split(" (", 1)[0]
                if name.startswith(str(libraries) + "/"):
                    new = "@rpath/" + name[len(str(libraries)) + 1:]
                    subprocess.run(["install_name_tool", "-change", name, new, str(file)], check=True)
            wanted = f"@loader_path/{relative}"
            if wanted not in existing_rpaths(file):
                subprocess.run(["install_name_tool", "-add_rpath", wanted, str(file)], check=True)
            root = framework_root(file, directory)
            if root is not None:
                # Signing the inner binary directly fails with
                # "bundle format is ambiguous"; the bundle is signed below.
                frameworks.add(root)
                continue
            subprocess.run(macos_sign(file), check=True)
    for framework in sorted(frameworks):
        subprocess.run(macos_sign(framework), check=True)


def deploy(directory, qmake=None):
    if qmake:
        deploy_qt(directory, qmake)
    elif not _is_windows():
        prepare_binaries(directory)
    windows_sign(directory)


def archive(directory, destination, *, editor=False):
    size = 0
    # Bundled tools can carry a reproducible timestamp older than ZIP supports.
    with zipfile.ZipFile(
        destination, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=6, strict_timestamps=False
    ) as bundle:
        for file in sorted(directory.rglob("*")):
            if file.is_file():
                size += file.stat().st_size
                bundle.write(file, file.relative_to(directory).as_posix())
    checksum = hashlib.sha256()
    limit = hub_download.MAX_ARCHIVE if editor else hub_download.MAX_ASSET
    if destination.stat().st_size > limit or size > hub_download.MAX_EXTRACTED:
        raise ValueError("Release exceeds the download limits: reduce the packaged files")
    with destination.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            checksum.update(chunk)
    return {"size": destination.stat().st_size, "unpacked_size": size, "sha256": checksum.hexdigest(), "format": "zip"}


def split_editor(directory, entry):
    """Keep the signed ZIP intact until after notarization, then split large assets."""
    if entry["size"] <= hub_download.MAX_ASSET:
        return
    archive_path = directory / entry["asset"]
    parts = []
    with archive_path.open("rb") as source:
        remaining = entry["size"]
        while remaining:
            suffix = f".{len(parts) + 1:03d}"
            asset = entry["asset"] + suffix
            size = min(remaining, hub_download.MAX_ASSET)
            digest = hashlib.sha256()
            with (directory / asset).open("xb") as output:
                left = size
                while left:
                    block = source.read(min(left, 1024 * 1024))
                    if not block:
                        raise ValueError("Truncated editor archive: rebuild the package")
                    digest.update(block)
                    output.write(block)
                    left -= len(block)
            parts.append({"asset": asset, "size": size, "sha256": digest.hexdigest(),
                          "url": entry["url"] + suffix})
            remaining -= size
    entry["parts"] = parts
    hub_download.check_parts(entry)
    archive_path.unlink()


def build_engine_kit(directory):
    # The packaging runner gets compiled components without their generated Cargo patches.
    env = os.environ.copy()
    env.pop("BLOCKLOOM_PATCHED_DEPS_DIR", None)
    subprocess.check_call([sys.executable, "scripts/run-bash.py", "scripts/prepare-patched-deps.sh"], env=env)
    shell = Path("target/release") / ("blockloom-shell" + (".exe" if os.name == "nt" else ""))
    with hub.short_folder() as folder:
        args = {"out": str(folder / "kit"), "source": str(Path.cwd())}
        subprocess.check_call([str(shell), "--no-state", "--eval", "engine-kit " + json.dumps(args)])
        shutil.move(folder / "kit", directory / "engine")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path("artifacts"))
    parser.add_argument("--tag")
    parser.add_argument("--repo", default="Blockworked/Blockloom")
    parser.add_argument("--qmake", help="Explicitly include a Qt kit for legacy builds")
    args = parser.parse_args()
    version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
    hub_download.version(version)
    tag = args.tag or version
    if tag != version:
        raise ValueError("Release tag must match the editor package version")
    args.output.mkdir(parents=True, exist_ok=True)
    target = hub.host_target()
    with tempfile.TemporaryDirectory(prefix="blockloom-package-") as temporary:
        directory = Path(temporary) / "editor"
        hub_install.stage(Path("target/release"), directory, build_output=True)
        for helper in ("play-internal.py", "android-export.py"):
            shutil.copy2(Path("scripts") / helper, directory)
        rust = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
        channel = tomllib.loads(Path("rust-toolchain.toml").read_text())["toolchain"]["channel"]
        bundle_rust(rust, directory / "tools/rust", channel)
        stage_script_guest(Path("blockloom-script-guest"), directory / "script-guest")
        build_engine_kit(directory)
        manifest = {"kind": "release", "version": version, "target": target,
                    "tools": {"rust": {"channel": channel}, "android-rust-targets": list(hub.ANDROID_TARGETS)},
                    "android_versions": hub_download.android_versions(Path(__file__).resolve().parent.parent)}
        hub.validate_tools(directory, manifest["tools"])
        hub.write_json(directory / hub.MANIFEST, manifest)
        deploy(directory, args.qmake)
        name = f"blockloom-{version}-{target}.zip"
        entry = {**archive(directory, args.output / name, editor=True), **manifest, "asset": name,
                 "url": f"https://github.com/{args.repo}/releases/download/{quote(tag, safe='')}/{name}"}
        notarize(args.output / name)
        split_editor(args.output, entry)
        hub.write_json(args.output / f"catalog-{target}.json", {"schema": 1, "releases": [entry]})
        # What the other desktops need to build games for this one.
        export = importlib.import_module("export-platform")
        export.pack(args.output, version, args.repo, Path("target/release") / ("blockloom-shell" + export.SUFFIX),
                    export.player_in(directory))
        launcher = Path(temporary) / "hub"
        launcher.mkdir()
        suffix = ".exe" if os.name == "nt" else ""
        shutil.copy2(Path("target/release") / ("blockloom-hub" + suffix), launcher)
        deploy(launcher, args.qmake)
        (launcher / "README.txt").write_text("Private releases use gh auth login.\n")
        archive(launcher, args.output / f"blockloom-hub-{version}-{target}.zip")
        notarize(args.output / f"blockloom-hub-{version}-{target}.zip")


if __name__ == "__main__":
    main()

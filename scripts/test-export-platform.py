#!/usr/bin/env python3
"""Check the stand-in libraries and cross compiler behind export platforms."""

import hashlib
import importlib
import io
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import cross_tools
import hub_download
import link_stubs

export = importlib.import_module("export-platform")


def macho_object(names):
    """A Mach-O object whose symbol table is `names`: (name, defined)."""
    strings = b"\0"
    entries = b""
    for name, defined in names:
        entries += struct.pack("<IBBHQ", len(strings), 0x0F if defined else 0x01, 0, 0, 0)
        strings += name.encode() + b"\0"
    symbols = 32 + 24
    header = b"\xcf\xfa\xed\xfe" + struct.pack("<7I", 0, 0, 1, 1, 24, 0, 0)
    command = struct.pack("<6I", 2, 24, symbols, len(names), symbols + len(entries), len(strings))
    return header + command + entries + strings


def platform_manifest(target, rust_target, version="1.2.3"):
    """A current export.json for offline platform fixtures."""
    return {"format": 1, "version": version, "target": target, "rust_target": rust_target,
            "rustc": "rustc 1.90.0", "pack": 1, "script_abi": 1, "logic_abi": 1}


class ExportPlatformTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)

    def test_only_default_versions_of_a_library_are_stood_in_for(self):
        dump = ("0000000000001000 g    DF .text\t0000000000000010  GLIBC_2.38  fmod\n"
                "0000000000001100 g    DF .text\t0000000000000010 (GLIBC_2.2.5) fmod\n"
                "0000000000000000      DF *UND*\t0000000000000000  GLIBC_2.2.5 puts\n"
                "0000000000000004 g    D  .tbss\t0000000000000004  GLIBC_PRIVATE errno\n"
                "0000000000002000  w   DO .data\t0000000000000008  GLIBC_2.2.5 environ\n")
        self.assertEqual(link_stubs.elf_symbols(dump), [
            ("GLIBC_2.38", "fmod", "function", False, 1),
            ("GLIBC_PRIVATE", "errno", "tls_object", False, 4),
            ("GLIBC_2.2.5", "environ", "object", True, 8)])

    @unittest.skipUnless(sys.platform == "linux" and shutil.which("objdump"), "needs binutils")
    def test_a_program_linked_with_the_stand_ins_runs_with_the_real_libraries(self):
        stubs, work = self.root / "stubs", self.root / "work"
        stubs.mkdir()
        work.mkdir()
        link_stubs.linux_stubs(stubs, work)
        self.assertLess(sum(file.stat().st_size for file in stubs.iterdir()), 1024 * 1024)
        source = self.root / "lib.c"
        source.write_text("#include <math.h>\n#include <string.h>\n"
                          "double grow(double x, const char *s) { return pow(x, 3) + strlen(s); }\n")
        library = self.root / "lib.so"
        subprocess.check_call(["cc", "-shared", "-fPIC", "-fno-builtin", "-nostdlib", "-o", str(library), str(source),
                               f"-L{stubs}", "-lm", "-lc"])
        import ctypes
        grow = ctypes.CDLL(str(library)).grow
        grow.restype, grow.argtypes = ctypes.c_double, [ctypes.c_double, ctypes.c_char_p]
        self.assertEqual(grow(2.0, b"abc"), 11.0)

    def test_macos_stand_ins_name_what_rust_calls(self):
        libraries, output = self.root / "lib", self.root / "out"
        libraries.mkdir()
        output.mkdir()
        members = [macho_object([("_malloc", False), ("_iconv", False), ("_ours", True), ("__RNvInternal", False)]),
                   macho_object([("_ours", False), ("_write", False)])]
        data = b"!<arch>\n"
        for member in members:
            data += b"a.o/".ljust(16) + b"0".ljust(32) + str(len(member)).encode().ljust(10) + b"`\n" + member
            data += b"\n" * (len(member) % 2)
        (libraries / "libstd-1.rlib").write_bytes(data)
        self.assertEqual(link_stubs.macos_imports(libraries), ["_iconv", "_malloc", "_write"])
        link_stubs.macos_stubs(libraries, output, "arm64")
        system = (output / "libSystem.tbd").read_text()
        self.assertIn("'_write'", system)
        self.assertIn("'_powf'", system)
        self.assertNotIn("_iconv", system)
        self.assertIn("'_iconv'", (output / "libiconv.tbd").read_text())

    def test_missing_target_library_names_the_rustup_fix(self):
        sysroot = self.root / "sysroot"
        target = "x86_64-pc-windows-gnullvm"
        libraries = sysroot / "lib/rustlib" / target / "lib"
        with patch.object(export, "rustc", return_value=str(sysroot)):
            with self.assertRaises(ValueError) as caught:
                export.rust_libraries(target)
            self.assertEqual(str(caught.exception),
                             f"Rust's standard library for {target} isn't here: run rustup target add {target}")
            libraries.mkdir(parents=True)
            (libraries / "libstd-fixture.rlib").write_bytes(b"fixture")
            self.assertEqual(export.rust_libraries(target), libraries)

    def test_engine_refuses_missing_target_libraries_before_compiling(self):
        sysroot = self.root / "sysroot"
        target = "x86_64-pc-windows-gnullvm"
        (sysroot / "lib/rustlib" / target / "lib").mkdir(parents=True)
        platform = self.root / "platform"
        platform.mkdir()
        (platform / "export.json").write_text(json.dumps(
            platform_manifest("x86_64-pc-windows-msvc", target)))
        kit = self.root / "kit"
        with patch.object(export.hub, "host_target", return_value="x86_64-unknown-linux-gnu"), \
                patch.object(export, "zig_program", return_value=self.root / "zig"), \
                patch.object(export, "rustc", return_value=str(sysroot)), \
                patch.object(export.subprocess, "check_call") as run:
            with self.assertRaises(ValueError) as caught:
                export.engine(platform, self.root / "out", "1.2.3", "a/b", self.root / "shell", kit)
            run.assert_not_called()
        self.assertEqual(str(caught.exception),
                         f"Rust's standard library for {target} isn't here: run rustup target add {target}")
        self.assertFalse(kit.exists())

    def test_missing_or_truncated_macos_libraries_are_refused(self):
        libraries, output = self.root / "libraries", self.root / "stubs"
        libraries.mkdir()
        output.mkdir()
        (libraries / "libstd-truncated.rlib").write_bytes(b"!<arch>\na.o/".ljust(24))
        with self.assertRaises(ValueError) as caught:
            link_stubs.macos_stubs(libraries, output, "arm64")
        self.assertIn("No system calls found", str(caught.exception))
        self.assertIn("pass the target's Rust library folder", str(caught.exception))
        self.assertEqual(list(output.iterdir()), [])
        with patch.object(link_stubs.subprocess, "check_output", return_value="/missing/libasound.so.2\n"):
            with self.assertRaises(ValueError) as caught:
                link_stubs.installed("libasound.so.2")
        self.assertEqual(str(caught.exception), "libasound.so.2 isn't installed: install its development package")

    def test_truncated_platform_zip_is_refused_before_cross_tools(self):
        archive = self.root / "platform.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            bundle.writestr("export.json", json.dumps(
                platform_manifest("x86_64-pc-windows-msvc", "x86_64-pc-windows-gnullvm")))
            bundle.writestr("player/blockloom-runtime.exe", b"fixture" * 128)
        data = archive.read_bytes()
        archive.write_bytes(data[:len(data) // 2])
        output = self.root / "out"
        with patch.object(export.hub, "host_target", return_value="x86_64-unknown-linux-gnu"), \
                patch.object(export, "zig_program", return_value=self.root / "zig"), \
                patch.object(export.subprocess, "check_call") as run:
            with self.assertRaises(zipfile.BadZipFile):
                export.engine(archive, output, "1.2.3", "a/b", self.root / "shell")
            run.assert_not_called()
        self.assertFalse(output.exists())
        with self.assertRaises(zipfile.BadZipFile):
            export.describe(archive, "1.2.3", "x86_64-pc-windows-msvc", "a/b")

    def test_truncated_rust_mingw_archive_is_rejected_after_checksum(self):
        bundle = io.BytesIO()
        with tarfile.open(fileobj=bundle, mode="w:xz") as archive:
            info = tarfile.TarInfo("self-contained/libstd.rlib")
            body = b"fixture" * 256
            info.size = len(body)
            archive.addfile(info, io.BytesIO(body))
        data = bundle.getvalue()
        truncated = data[:len(data) // 2]
        channel = f'''[pkg.rust-mingw.target.x86_64-pc-windows-gnullvm]
xz_url = "https://example.org/rust-mingw.tar.xz"
xz_hash = "{hashlib.sha256(truncated).hexdigest()}"
'''.encode()
        responses = [io.BytesIO(channel), io.BytesIO(truncated)]
        urls = []

        def download(url):
            urls.append(url)
            return responses.pop(0)

        work = self.root / "work"
        work.mkdir()
        destination = work / "rust-mingw"
        with patch.object(export.urllib.request, "urlopen", side_effect=download):
            with self.assertRaises(tarfile.ReadError):
                export.rust_mingw("1.2.3", "x86_64-pc-windows-gnullvm", destination)
        self.assertEqual(urls, ["https://static.rust-lang.org/dist/channel-rust-1.2.3.toml",
                                "https://example.org/rust-mingw.tar.xz"])
        self.assertFalse(destination.exists())

    def test_engine_refuses_incomplete_json_and_unsupported_targets(self):
        host = "x86_64-unknown-linux-gnu"
        metadata = [
            (json.dumps(platform_manifest(host, host)), ValueError, "build it on that desktop"),
            (json.dumps(platform_manifest("aarch64-apple-darwin", "aarch64-apple-darwin")),
             ValueError, "build it on that desktop"),
            (json.dumps({"target": "x86_64-pc-windows-msvc"}), KeyError, "rust_target"),
            ('{"format": 1, "target": "x86_64-pc-windows-msvc"', json.JSONDecodeError, "delimiter"),
        ]
        for index, (text, error, reason) in enumerate(metadata):
            folder = self.root / f"platform-{index}"
            folder.mkdir()
            (folder / "export.json").write_text(text)
            with patch.object(export.hub, "host_target", return_value=host), \
                    patch.object(export, "zig_program", return_value=self.root / "zig"), \
                    patch.object(export.subprocess, "check_call") as run:
                with self.assertRaisesRegex(error, reason):
                    export.engine(folder, self.root / f"out-{index}", "1.2.3", "a/b", self.root / "shell")
                run.assert_not_called()

    def test_catalog_metadata_rejects_duplicate_platform_entries(self):
        folder = self.root / "platform"
        folder.mkdir()
        (folder / "export.json").write_text(json.dumps(
            platform_manifest("x86_64-pc-windows-msvc", "x86_64-pc-windows-gnullvm")))
        target, host = "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"
        export.finish(folder, self.root / "out", "engine", "1.2.3", target, "a/b", host)
        catalog = json.loads((self.root / "out/catalog-engine.json").read_text())
        hub_download.catalog_data(catalog, "")
        stale = {**catalog["platforms"][0], "asset": "engine-old.zip"}
        duplicate = {**catalog, "platforms": [*catalog["platforms"], stale]}
        with self.assertRaisesRegex(ValueError, "duplicate"):
            hub_download.catalog_data(duplicate, "")

    def test_the_cross_compiler_gets_its_arguments_without_clangs_target(self):
        self.assertEqual(cross_tools.compile_arguments(["--target=x86_64-pc-windows-gnullvm", "-m64", "-O2", "a b.c"]),
                         ["-O2", "a b.c"])
        log = ("ld.lld --verbose /cache/old/libc++.a\nld.lld -o out /cache/1/Scrt1.o "
               "/cache/2/libc++.a -L/\n")
        self.assertEqual(sorted(cross_tools.linked_files(log)), ["libc++.a", "scrt1.o"])
        lines = b'"-L"\n"D:\\ssl\\out\\build\\"\r\n"-o"\n"D:\\a b\\x.so"'
        self.assertEqual(cross_tools.without_closing_backslashes(lines), lines.replace(b'build\\"', b'build"'))

    @unittest.skipIf(os.name == "nt", "a shell stands in for Zig")
    def test_launchers_run_zig_for_the_target(self):
        zig = self.root / "my zig"
        # What clang prints for -v.
        listed = "#include <...> search starts here:\\n /zig/any-windows-any\\nEnd of search list.\\n"
        zig.write_text(f"#!/bin/sh\ncase \" $* \" in *' -v '*) printf '{listed}' >&2; exit;; esac\n"
                       "for word in \"$@\"; do echo \"[$word]\"; done\n")
        zig.chmod(0o755)
        env = cross_tools.environment("x86_64-pc-windows-gnullvm", zig, self.root / "tools")
        output = subprocess.check_output([env["CC_x86_64_pc_windows_gnullvm"], "--target=x", "-DA=b c"], text=True)
        self.assertIn("[cc]\n[-target]\n[x86_64-windows-gnu]\n", output)
        self.assertTrue(output.endswith("[-DA=b c]\n"))
        self.assertIn('-isystem "/zig/any-windows-any"', env["BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnullvm"])
        tool = env["PKG_CONFIG_x86_64_pc_windows_gnullvm"]
        self.assertEqual(subprocess.check_output([tool, "--libs", "--cflags", "alsa"], text=True), "-lasound\n")

    def test_a_download_is_described_for_the_catalog(self):
        folder = self.root / "platform"
        folder.mkdir()
        (folder / "export.json").write_text("{}")
        target, host = "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"
        archive = export.finish(folder, self.root / "out", "engine", "1.2.3", target, "a/b", host)
        with zipfile.ZipFile(archive) as bundle:
            self.assertEqual(bundle.namelist(), ["export.json"])
        catalog = json.loads((self.root / "out/catalog-engine.json").read_text())
        entry = catalog["platforms"][0]
        self.assertEqual((entry["target"], entry["host"], entry["unpacked_size"]), (target, host, 2))
        self.assertEqual(entry["url"], "https://github.com/a/b/releases/download/1.2.3/engine.zip")


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Check the stand-in libraries and cross compiler behind export platforms."""

import importlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

import cross_tools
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

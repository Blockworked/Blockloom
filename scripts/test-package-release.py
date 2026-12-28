#!/usr/bin/env python3
"""Check packaged archive integrity and isolated CI build components."""

import importlib.util
import json
import os
from pathlib import Path
import tempfile
import tarfile
import unittest
from unittest.mock import patch
import zipfile

import hub_download


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


packaging = load("package-release")
build = load("ci-build")
catalogs = load("release-catalog")
android = load("android-players")


class PackageTests(unittest.TestCase):
    def test_windows_staging_keeps_long_rust_object_names_under_max_path(self):
        with tempfile.TemporaryDirectory() as runner, \
                patch.object(packaging, "_is_windows", return_value=True), \
                patch.dict(os.environ, {"RUNNER_TEMP": runner}):
            with packaging.package_scratch() as scratch:
                root = Path(scratch)
                self.assertEqual(root.parent.resolve(), Path(runner).resolve())
                package = "wasmtime-internal-versioned-export-macros"
                name = package.replace("-", "_")
                obj = f"{name}-{'a' * 16}.{name}.{'b' * 16}-cgu.0.rcgu.o"
                target = Path(r"D:\a\_temp") / root.name / "e/engine/target/release/build"
                self.assertLess(len(str(target / package / ("a" * 16) / "out" / obj)), 260)
            self.assertFalse(root.exists())

    def test_packaging_prepares_patches_before_invoking_the_engine_kit(self):
        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(packaging.subprocess, "check_call") as run, \
                patch.dict(os.environ, {"BLOCKLOOM_PATCHED_DEPS_DIR": "another-build"}):
            packaging.build_engine_kit(Path(temporary))
            prepare, kit = run.call_args_list
            self.assertIn("scripts/prepare-patched-deps.sh", prepare.args[0])
            self.assertNotIn("BLOCKLOOM_PATCHED_DEPS_DIR", prepare.kwargs["env"])
            self.assertTrue(kit.args[0][-1].startswith("engine-kit "))
            self.assertEqual(json.loads(kit.args[0][-1].split(" ", 1)[1]),
                             {"out": str(Path(temporary) / "engine"), "source": str(Path.cwd())})
            run.reset_mock()
            run.side_effect = packaging.subprocess.CalledProcessError(1, "prepare")
            with self.assertRaises(packaging.subprocess.CalledProcessError):
                packaging.build_engine_kit(Path(temporary))
            run.assert_called_once()

    def test_archive_integrity_and_no_directory_prefix(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            directory = root / "bundle"
            (directory / "players").mkdir(parents=True)
            (directory / "editor").write_bytes(b"exe")
            (directory / "players/web.wasm").write_bytes(b"wasm")
            os.utime(directory / "players/web.wasm", (86400, 86400))
            archive = root / "archive.zip"
            entry = packaging.archive(directory, archive)
            self.assertEqual(entry["unpacked_size"], 7)
            hub_download.verify_file(archive, entry["sha256"], entry["size"])
            with zipfile.ZipFile(archive) as data:
                data.extractall(root / "out")
            self.assertEqual((root / "out/players/web.wasm").read_bytes(), b"wasm")
            with zipfile.ZipFile(archive) as data:
                self.assertEqual(data.namelist(), ["editor", "players/web.wasm"])
                self.assertEqual(data.getinfo("players/web.wasm").date_time, (1980, 1, 1, 0, 0, 0))

    def test_split_release_checks_each_part_and_the_joined_archive(self):
        with tempfile.TemporaryDirectory() as temporary, patch.object(hub_download, "MAX_ASSET", 1024):
            root = Path(temporary)
            source = root / "editor"
            source.mkdir()
            original = os.urandom(2100)
            (source / "game").write_bytes(original)
            archive = root / "editor.zip"
            entry = {**packaging.archive(source, archive, editor=True), "asset": archive.name,
                     "url": "https://example.org/editor.zip", "version": "1.0.0", "target": "linux"}
            packaging.split_editor(root, entry)
            self.assertFalse(archive.exists())
            self.assertEqual([p["asset"] for p in entry["parts"]],
                             ["editor.zip.001", "editor.zip.002", "editor.zip.003"])
            self.assertEqual(hub_download.catalog_data({"schema": 1, "releases": [entry]}, "linux"), [entry])
            with hub_download.editor_archive(root, entry) as package, zipfile.ZipFile(package) as editor:
                self.assertEqual(editor.read("game"), original)
            for bad in [{"parts": entry["parts"][::-1]}, {"parts": []}, {"size": entry["size"] - 1},
                        {"parts": [{**entry["parts"][0], "url": "http://example.org"}, *entry["parts"][1:]]}]:
                with self.assertRaises(ValueError):
                    hub_download.check_parts({**entry, **bad})
            with self.assertRaisesRegex(ValueError, "Joined editor"):
                with hub_download.editor_archive(root, {**entry, "sha256": "0" * 64}):
                    self.fail("Accepted the wrong complete archive")
            part = root / "editor.zip.002"
            part.write_bytes(b"x" * 1024)
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                with hub_download.editor_archive(root, entry):
                    self.fail("Accepted a corrupt part")
            part.unlink()
            with self.assertRaises(FileNotFoundError):
                with hub_download.editor_archive(root, entry):
                    self.fail("Accepted a missing part")

    def test_deploy_helpers_skip_objects_and_tools(self):
        import struct
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for etype in (1, 2, 3):
                header = (b"\x7fELF" + bytes([2, 1, 1, 0]) + b"\x00" * 8
                          + struct.pack("<H", etype) + b"\x00" * 34)
                (root / f"elf{etype}").write_bytes(header)
                self.assertEqual(packaging.elf_type(root / f"elf{etype}"), etype)
            self.assertIsNone(packaging.elf_type(Path(__file__)))
            for ftype, needs in ((1, False), (2, True), (6, True), (8, True)):
                binary = (root / f"thin{ftype}")
                binary.write_bytes(b"\xcf\xfa\xed\xfe" + struct.pack("<III", 0x0100000C, 2, ftype) + b"\x00" * 16)
                self.assertEqual(packaging.macho_filetypes(binary), [ftype])
                self.assertEqual(packaging.macho_needs_rpath(binary), needs)
            self.assertEqual(packaging.macho_filetypes(Path(__file__)), [])
            source = root / "source"
            (source / "nested").mkdir(parents=True)
            (source / "keep.so").write_bytes(b"lib")
            (source / "skip.o").write_bytes(b"object")
            (source / "nested" / "skip.cpp.o").write_bytes(b"object")
            packaging.copy_tree(source, root / "destination")
            self.assertTrue((root / "destination/keep.so").is_file())
            self.assertFalse((root / "destination/skip.o").exists())
            self.assertFalse((root / "destination/nested/skip.cpp.o").exists())

    def test_script_guest_kit_ships_without_build_output(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            kit = root / "kit"
            for keep in ("python/build.sh", "kotlin/wasi_snapshot_preview1.reactor.wasm",
                         "templates/minimal.py", "wit/world.wit"):
                (kit / keep).parent.mkdir(parents=True, exist_ok=True)
                (kit / keep).write_text("x")
            for skip in ("kotlin/.gradle/cache", "kotlin/build/out", "target/debug/x"):
                (kit / skip).parent.mkdir(parents=True, exist_ok=True)
                (kit / skip).write_text("x")
            packaging.stage_script_guest(kit, root / "editor/script-guest")
            shipped = root / "editor/script-guest"
            self.assertTrue((shipped / "python/build.sh").is_file())
            self.assertTrue((shipped / "kotlin/wasi_snapshot_preview1.reactor.wasm").is_file())
            self.assertFalse((shipped / "kotlin/.gradle").exists())
            self.assertFalse((shipped / "kotlin/build").exists())
            self.assertFalse((shipped / "target").exists())
        # The real kit has every language's build script.
        real = Path(__file__).resolve().parent.parent / "blockloom-script-guest"
        for language in ("python", "js", "go", "csharp", "kotlin"):
            self.assertTrue((real / language / "build.sh").is_file(), language)

    def test_framework_root_selects_outermost_bundle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            directory = root / "editor"
            bundle = directory / "lib" / "Foo.framework"
            inner = bundle / "Versions" / "A" / "Foo"
            top = bundle / "Foo"
            plain = directory / "lib" / "libplain.dylib"
            self.assertEqual(packaging.framework_root(inner, directory), bundle)
            self.assertEqual(packaging.framework_root(top, directory), bundle)
            self.assertIsNone(packaging.framework_root(plain, directory))
            self.assertIsNone(packaging.framework_root(bundle / ".." / "other", root / "elsewhere"))

    def test_gpui_bundles_skip_qt_and_sign_native_binaries(self):
        import struct
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            header = b"\xcf\xfa\xed\xfe" + struct.pack("<III", 0x0100000C, 2, 2)
            (root / "tools").mkdir()
            (root / "tools" / "rustc").write_bytes(header)
            (root / "blockloom").write_bytes(header)
            with patch.object(packaging, "deploy_qt") as qt, \
                    patch.object(packaging, "_is_windows", return_value=False), \
                    patch.object(packaging.sys, "platform", "darwin"), \
                    patch.object(packaging.subprocess, "check_output", return_value=""), \
                    patch.object(packaging.subprocess, "run") as run:
                packaging.deploy(root)
                qt.assert_not_called()
                signed = [call.args[0][-1] for call in run.call_args_list if call.args[0][0] == "codesign"]
                self.assertEqual(signed, [str(root / "blockloom")])
                self.assertNotIn("install_name_tool", [call.args[0][0] for call in run.call_args_list])
            self.assertFalse((root / "qt.conf").exists())

    def test_deploy_qt_signs_frameworks_as_bundles(self):
        import struct
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            header = (b"\xcf\xfa\xed\xfe" + struct.pack("<III", 0x0100000C, 2, 2) + b"\x00" * 16)
            libs = root / "qtlib"
            (libs / "Foo.framework" / "Versions" / "A").mkdir(parents=True)
            (libs / "Foo.framework" / "Versions" / "A" / "Foo").write_bytes(header)
            try:
                (libs / "Foo.framework" / "Versions" / "Current").symlink_to("A", target_is_directory=True)
                (libs / "Foo.framework" / "Foo").symlink_to("Versions/Current/Foo")
            except OSError as error:
                self.skipTest(f"cannot create symlinks here: {error}")
            (libs / "libplain.dylib").write_bytes(header)
            plugins = root / "qtplugins"
            plugins.mkdir()
            (plugins / "libqcocoa.dylib").write_bytes(header)
            qml = root / "qtqml"
            qml.mkdir()
            queries = {"QT_INSTALL_PLUGINS": plugins, "QT_INSTALL_QML": qml, "QT_INSTALL_LIBS": libs}
            directory = root / "editor"
            directory.mkdir()
            calls = []

            def check_output(cmd, text=False):
                if cmd[1] == "-query":
                    return str(queries[cmd[2]])
                if cmd[0] == "otool" and cmd[1] == "-L":
                    return cmd[2] + ":\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n"
                if cmd[0] == "otool" and cmd[1] == "-l":
                    return ""
                raise AssertionError(cmd)

            def run(cmd, check=False):
                calls.append(cmd)

            with patch.object(packaging.subprocess, "check_output", side_effect=check_output), \
                    patch.object(packaging.subprocess, "run", side_effect=run), \
                    patch.object(packaging, "_is_windows", return_value=False), \
                    patch.object(packaging.sys, "platform", "darwin"):
                packaging.deploy_qt(directory, "qmake")
            copied = directory / "lib" / "Foo.framework"
            # The symlinked layout is what makes the copy a bundle codesign accepts.
            self.assertTrue((copied / "Foo").is_symlink())
            self.assertTrue((copied / "Versions" / "Current").is_symlink())
            signed = [cmd[-1] for cmd in calls if cmd[0] == "codesign"]
            bundle = str(directory / "lib" / "Foo.framework")
            self.assertEqual(signed.count(bundle), 1)
            for target in signed:
                self.assertFalse(target.endswith("Foo.framework/Foo"))
                self.assertFalse(target.endswith("Versions/A/Foo"))
            self.assertIn(str(directory / "lib" / "libplain.dylib"), signed)
            self.assertIn(str(directory / "plugins" / "libqcocoa.dylib"), signed)
            patched = [cmd[-1] for cmd in calls if cmd[0] == "install_name_tool"]
            real = str(directory / "lib" / "Foo.framework" / "Versions" / "A" / "Foo")
            self.assertIn(real, patched)
            # One real binary means one patch, not one per flattened copy.
            self.assertEqual(patched.count(real), 1)
            self.assertTrue((directory / "qt.conf").is_file())

    def test_signing_is_ad_hoc_until_a_certificate_is_set(self):
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("BLOCKLOOM_MACOS_SIGN_IDENTITY", None)
            self.assertEqual(packaging.macos_sign(Path("x")), ["codesign", "--force", "--sign", "-", "x"])
        with patch.dict(os.environ, {"BLOCKLOOM_MACOS_SIGN_IDENTITY": "Developer ID Application: Someone"}):
            command = packaging.macos_sign(Path("x"))
            self.assertEqual(command[-1], "x")
            self.assertIn("runtime", command)
            self.assertTrue(Path(command[command.index("--entitlements") + 1]).is_file())
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "tools/rust").mkdir(parents=True)
            for name in ("blockloom.exe", "Qt6Core.dll", "tools/rust/rustc.exe", "qt.conf"):
                (root / name).write_bytes(b"x")
            calls = []
            with patch.dict(os.environ, {"BLOCKLOOM_WINDOWS_CERT": "c.pfx"}), \
                    patch.object(packaging, "_is_windows", return_value=True), \
                    patch.object(packaging.shutil, "which", return_value="signtool"), \
                    patch.object(packaging.subprocess, "run", side_effect=lambda cmd, check: calls.append(cmd)):
                signed = packaging.windows_sign(root)
            self.assertEqual({f.name for f in signed}, {"Qt6Core.dll", "blockloom.exe"})
            self.assertEqual(len(calls), 1)
            with patch.dict(os.environ, {"BLOCKLOOM_WINDOWS_CERT": ""}):
                self.assertEqual(packaging.windows_sign(root), [])
        with patch.dict(os.environ, {"BLOCKLOOM_NOTARY_KEY": "k.p8"}), patch.object(packaging.sys, "platform", "darwin"):
            os.environ.pop("BLOCKLOOM_NOTARY_KEY_ID", None)
            with self.assertRaises(ValueError):
                packaging.notarize(Path("a.zip"))

    def test_ci_profiles_and_no_system_install(self):
        for shipping in (False, True):
            for component in ("editor", "native", "web"):
                with self.subTest(shipping=shipping, component=component), \
                        patch.dict(os.environ, {"BLOCKLOOM_INSTALL_DIR": "system", "CARGO_BUILD_JOBS": "4"}), \
                        patch("sys.argv", ["ci-build", "--component", component, *(["--shipping"] if shipping else [])]), \
                        patch.object(build.subprocess, "run") as commands, \
                        patch.object(build.replace, "just_exe", return_value="just"), \
                        patch.object(build.replace, "host_target", return_value="fixture"), \
                        patch.object(build, "archive_outputs") as archive:
                    self.assertEqual(build.main(), 0)
                    self.assertEqual(os.environ["CARGO_BUILD_JOBS"], "4")
                    self.assertNotIn("BLOCKLOOM_INSTALL_DIR", os.environ)
                    archive.assert_called_once_with(component)
                    calls = [call.args[0] for call in commands.call_args_list]
                    expected = {"editor": ["just", "build"],
                                "native": ["just", "player" if shipping else "_stage-release-player"],
                                "web": ["just", "web-player", "dist" if shipping else "release"]}
                    self.assertIn(expected[component], calls)
                    self.assertEqual(any("web-tools" in call for call in calls), component == "web")
                    self.assertEqual(any("-p" in call for call in calls), component == "native" and not shipping)
                    self.assertFalse(any("install" in call or "uninstall" in call for call in calls))

    def test_component_artifacts_preserve_paths_and_modes(self):
        with tempfile.TemporaryDirectory() as temporary, patch.object(build.replace, "host_target", return_value="fixture"):
            previous = Path.cwd()
            try:
                os.chdir(temporary)
                directory = Path("target/release")
                directory.mkdir(parents=True)
                suffix = ".exe" if os.name == "nt" else ""
                for name in ("blockloom", "blockloom-hub", "blockloom-runtime", "blockloom-server", "blockloom-shell",
                             "blockloom-mcp", "blockloom-plugin-worker"):
                    binary = directory / (name + suffix)
                    binary.write_bytes(b"exe")
                    binary.chmod(0o755)
                for name in ("blockloom-qt", "blockloom-hub-qt"):
                    (directory / (name + suffix)).write_bytes(b"legacy")
                (directory / "unused.rlib").write_bytes(b"cache")
                for target in ("fixture", "wasm32-unknown-unknown"):
                    player = directory / "players" / target
                    player.mkdir(parents=True)
                    (player / "payload").write_bytes(b"player")
                for component in ("editor", "native", "web"):
                    build.archive_outputs(component)
                    with tarfile.open("build-output.tar") as archive:
                        names = archive.getnames()
                        if component == "editor":
                            self.assertEqual(len(names), 7)
                            self.assertIn("target/release/blockloom-server" + suffix, names)
                            self.assertIn("target/release/blockloom-mcp" + suffix, names)
                            self.assertEqual(archive.getmember("target/release/blockloom" + suffix).mode & 0o111, 0o111)
                        else:
                            target = "fixture" if component == "native" else "wasm32-unknown-unknown"
                            self.assertEqual(names, [f"target/release/players/{target}", f"target/release/players/{target}/payload"])
            finally:
                os.chdir(previous)

    def test_catalog_merge_requires_all_platforms_and_checksums(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            content = root / "content"
            content.mkdir()
            (content / "editor").write_bytes(b"exe")
            def resolve(target, features):
                player = root / "test-player"
                player.write_text(f"{target} {features}", encoding="utf-8")
                return player
            index = android.package(root, "0.1.0", resolve)
            (content / "players").mkdir()
            (root / "android-players.json").rename(content / "players/android-players.json")
            players = root / "blockloom-android-players-0.1.0.zip"
            with zipfile.ZipFile(players) as bundle:
                self.assertEqual(len(index["players"]), 4)
                for triple in android.TRIPLES:
                    for variant, features in android.VARIANTS.items():
                        path = f"{triple}/{variant}/{android.LIBRARY}"
                        self.assertEqual(bundle.read(path).decode(), f"{triple} {features}")
            for target in ("windows", "linux", "macos"):
                name = target + ".zip"
                entry = {**packaging.archive(content, root / name), "version": "0.1.0", "target": target,
                         "asset": name, "url": "https://example.org/" + name}
                if target == "windows":
                    with patch.object(hub_download, "MAX_ASSET", entry["size"] // 2 + 1):
                        packaging.split_editor(root, entry)
                    self.assertEqual(len(entry["parts"]), 2)
                else:
                    packaging.split_editor(root, entry)
                    self.assertNotIn("parts", entry)
                (root / ("catalog-" + target + ".json")).write_text(json.dumps({"schema": 1, "releases": [entry]}))
            catalogs.combine(root)
            self.assertEqual(len(json.loads((root / "blockloom-catalog.json").read_bytes())["releases"]), 3)
            wrong = index["players"].copy()
            wrong[path] = "0" * 64
            with self.assertRaisesRegex(ValueError, "Wrong checksum"):
                catalogs.verify_players(players, {**index, "players": wrong})
            wrong["unknown.so"] = wrong.pop(path)
            with self.assertRaisesRegex(ValueError, "Incomplete"):
                catalogs.verify_players(players, {**index, "players": wrong})
            data = players.read_bytes()
            players.write_bytes(b"bad archive")
            with self.assertRaisesRegex(ValueError, "size"):
                catalogs.combine(root)
            players.write_bytes(data)
            (root / "linux.zip").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "size"):
                catalogs.combine(root)
            (root / "catalog-linux.json").unlink()
            with self.assertRaisesRegex(ValueError, "each desktop platform"):
                catalogs.combine(root)


if __name__ == "__main__":
    unittest.main()

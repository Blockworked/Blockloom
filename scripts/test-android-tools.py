#!/usr/bin/env python3
"""Offline tests for the export recipes and internal testing API."""

import contextlib
import hashlib
import importlib.util
import io
import json
import os
import ssl
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


play = load("play-internal")
export = load("android-export")
release = load("test-android-export")
players = load("android-players")


class PlayerTests(unittest.TestCase):
    def test_source_recipes_build_the_shell_without_signing_credentials(self):
        secrets = {release.STORE: "store", release.KEY: "key", "BLOCKLOOM_PLAY_ACCESS_TOKEN": "token"}
        with (patch.dict(os.environ, secrets), patch.object(players.subprocess, "run") as build,
              patch.object(players, "editor_ndk", side_effect=AssertionError)):
            players.main(["--build-shell"])
        build.assert_called_once()
        self.assertEqual(build.call_args.args[0][-2:], ["--bin", "blockloom-shell"])
        self.assertFalse(secrets.keys() & build.call_args.kwargs["env"].keys())

    def test_explicit_ndk_checks_the_shipping_variants_without_building_the_editor(self):
        with tempfile.TemporaryDirectory() as tmp:
            ndk = Path(tmp) / "Developer's NDK 27"
            toolchain = ndk / "build/cmake/android.toolchain.cmake"
            toolchain.parent.mkdir(parents=True)
            toolchain.touch()
            env = {"BLOCKLOOM_ANDROID_PLAYERS_NDK": str(ndk), "ANDROID_NDK_HOME": "wrong",
                   "CFLAGS_aarch64_linux_android": "-fPIC",
                   release.STORE: "test", release.KEY: "test", "BLOCKLOOM_PLAY_ACCESS_TOKEN": "test"}
            with (patch.dict(os.environ, env), patch.object(players.subprocess, "run") as run,
                  patch.object(players, "editor_ndk", side_effect=AssertionError)):
                players.main(["--check"])
            expected = [players.player_args(target, features)
                        for target in players.TRIPLES for features in players.VARIANTS.values()]
            calls = [c.args[0][2:] for c in run.call_args_list if "blockloom-runtime" in c.args[0]]
            self.assertEqual(calls, expected)
            self.assertEqual(len(run.call_args_list), 5)
            for call in run.call_args_list:
                cmd, child = call.args[0], call.kwargs["env"]
                self.assertEqual(cmd[:3], ["cargo", "check", "--locked"])
                target = cmd[cmd.index("--target") + 1]
                if "blockloom-meta-room" in cmd:
                    self.assertEqual(target, "aarch64-linux-android")
                row = target.replace("-", "_")
                linker = child[f"CARGO_TARGET_{row.upper()}_LINKER"]
                self.assertIn(target + "29-clang", linker)
                for tool, name in [("CC", "clang"), ("CXX", "clang++"), ("AR", "llvm-ar")]:
                    compiler = Path(child[f"{tool}_{row}"])
                    self.assertTrue(compiler.is_relative_to(ndk.resolve()))
                    self.assertEqual(compiler.stem, name)
                for key in ("CFLAGS", "CXXFLAGS"):
                    self.assertTrue(child[f"{key}_{row}"].endswith(f"--target={target}29"))
                if target == "aarch64-linux-android":
                    self.assertIn("-fPIC", child[f"CFLAGS_{row}"])
                self.assertFalse({release.STORE, release.KEY, "BLOCKLOOM_PLAY_ACCESS_TOKEN"} & child.keys())

    def test_windows_ndk_replaces_case_aliases_and_preserves_target_flags(self):
        with tempfile.TemporaryDirectory() as tmp:
            ndk = Path(tmp) / "NDK"
            toolchain = ndk / "build/cmake/android.toolchain.cmake"
            toolchain.parent.mkdir(parents=True)
            toolchain.touch()
            for target in players.TRIPLES:
                row = target.replace("-", "_")
                original = {"CC": "old", "CXX": "old", "AR": "old", "CFLAGS": "-fPIC", "CXXFLAGS": "-O2"}
                inherited = {f"{name}_{row.upper()}": value for name, value in original.items()}
                with (self.subTest(target=target), patch.object(players.sys, "platform", "win32"),
                      patch.dict(os.environ, inherited)):
                    child = players.environment(ndk, target)
                    self.assertFalse(inherited.keys() & child.keys())
                    for key in ("CFLAGS", "CXXFLAGS"):
                        self.assertEqual(child[f"{key}_{row}"], f"{original[key]} --target={target}29")
                    for key, exe in [("CC", "clang.exe"), ("CXX", "clang++.exe"), ("AR", "llvm-ar.exe")]:
                        self.assertEqual(Path(child[f"{key}_{row}"]).name, exe)
                    self.assertTrue(child[f"CARGO_TARGET_{row.upper()}_LINKER"].endswith("29-clang.cmd"))

    def test_ndk_fallback_uses_the_configured_shell_in_the_cargo_target_directory(self):
        env = {"CARGO_TARGET_DIR": "build files", release.KEY: "test"}
        status = json.dumps({"result": {"ndk_path": "sdk/ndk/27"}})
        with (patch.dict(os.environ, env, clear=True), patch.object(players.subprocess, "run") as build,
              patch.object(players.subprocess, "check_output", return_value=status) as query,
              patch.object(players, "check") as check):
            players.main(["--check"])
        self.assertIn("blockloom-shell", build.call_args.args[0])
        self.assertEqual(query.call_args.args[0][0].parent, Path("build files/release"))
        self.assertNotIn(release.KEY, build.call_args.kwargs["env"])
        self.assertNotIn(release.KEY, query.call_args.kwargs["env"])
        check.assert_called_once_with(Path("sdk/ndk/27"))


class ExportTests(unittest.TestCase):
    def test_device_smoke_uses_the_selected_abi_and_refuses_an_existing_installation(self):
        rows = [{"serial": "phone", "state": "device", "api_level": 36,
                 "abis": ["x86_64", "arm64-v8a"], "page_size": 16384}]
        with patch.object(release, "invoke", return_value=rows), contextlib.redirect_stdout(io.StringIO()):
            found = release.test_device("shell", {}, {"sdk_path": "/sdk"}, "phone")
            self.assertEqual(found[1:], ("phone", "x86_64-linux-android"))
            with self.assertRaises(ValueError):
                release.test_device("shell", {}, {}, "other")
        with (patch.object(release.subprocess, "check_output", return_value="package:example.game\n"),
              patch.object(release, "invoke") as install, patch.object(release.subprocess, "run") as remove):
            with self.assertRaisesRegex(RuntimeError, "already exists"):
                release.test_startup("shell", {}, found, Path("sample.aab"), "example.game")
            install.assert_not_called()
            remove.assert_not_called()

    def test_device_smoke_cleans_up_its_own_failed_launch_without_passing_signing_passwords(self):
        device = (Path("adb"), "serial", "aarch64-linux-android")
        env = {release.STORE: "test", release.KEY: "test", "PATH": "tools"}
        with (patch.object(release.subprocess, "check_output",
                           side_effect=["", "package:example.fresh\n", "Success", ""]) as adb,
              patch.object(release, "invoke", side_effect=RuntimeError("frame timeout")) as install):
            with self.assertRaisesRegex(RuntimeError, "frame timeout"):
                release.test_startup("shell", env, device, Path("fresh.aab"), "example.fresh")
            self.assertEqual(install.call_args.args[2], {"PATH": "tools"})
            self.assertEqual(adb.call_args_list[2].args[0],
                             [device[0], "-s", "serial", "uninstall", "example.fresh"])
            self.assertTrue(all(call.kwargs["env"] == {"PATH": "tools"} for call in adb.call_args_list))

    def test_a_returning_guest_must_generate_new_host_events(self):
        game = release.Sample("shell", {}, ("adb", "host", "x64"), "example.pair")
        game.pid = "1234"
        log = "second joined\nguest spawned\nguest input\nguest moved\nsecond left\nsecond joined\n"
        with patch.object(game, "command", return_value=log):
            self.assertTrue(game.marker("second joined", seconds=0, count=2))
            for marker in ("guest spawned", "guest input", "guest moved", "second left"):
                self.assertFalse(game.marker(marker, seconds=0, count=2), marker)

    def test_a_join_without_a_spawn_does_not_send_movement_to_a_parked_actor(self):
        host = release.Sample("shell", {}, ("adb", "host", "x64"), "example.pair")
        with (patch.object(release, "Sample") as sample, patch.object(release.time, "sleep"),
              patch.object(host, "key"), patch.object(host, "marker", side_effect=[True, True, False])):
            guest = sample.return_value.__enter__.return_value
            with self.assertRaisesRegex(AssertionError, "never entered"):
                host.play_together(("adb", "peer", "x64"), Path("game.aab"))
            guest.key.assert_called_once_with("J")

    def test_task_replacement_waits_for_the_new_game_and_checks_the_old_process(self):
        game = release.Sample("shell", {}, ("adb", "host", "x64"), "example.pair")
        game.pid = "1234"
        gap = release.subprocess.CalledProcessError(1, "pidof")
        with (patch.object(game, "command", side_effect=["", "1234", gap, "3456", ""]) as adb,
              patch.object(release.time, "sleep")):
            game.replace_task()
            self.assertEqual(game.pid, "3456")
            self.assertEqual(adb.call_args_list[0].args[-1], "example.pair/android.app.NativeActivity")
            self.assertEqual(adb.call_args.args[-2:], ("--pid", "1234"))
        with patch.object(game, "command", side_effect=["", "4567", "Fatal signal 11 (SIGSEGV)"]):
            with self.assertRaisesRegex(RuntimeError, "crashed"):
                game.replace_task()

    def test_pair_input_requires_the_foreground_sample_on_the_selected_device(self):
        game = release.Sample("shell", {play.TOKEN: "test"}, ("adb", "peer", "x64"), "example.pair")
        focus = "  mCurrentFocus=Window{744 u0 example.pair/android.app.NativeActivity}"
        with patch.object(release.subprocess, "check_output", return_value=focus + "\n") as adb:
            game.key("J")
            self.assertEqual(adb.call_args.args[0],
                             ["adb", "-s", "peer", "shell", "input", "keyevent", "--longpress", "KEYCODE_J"])
            self.assertNotIn(play.TOKEN, adb.call_args.kwargs["env"])
            game.key("HOME")
            self.assertNotIn("--longpress", adb.call_args.args[0])
            adb.reset_mock()
            adb.return_value = focus.replace("example.pair", "example.pair.other")
            with self.assertRaisesRegex(RuntimeError, "focus"):
                game.key("H")
            self.assertEqual(adb.call_count, 1)

    def test_tool_recipes_use_typed_parameters_and_private_child_environments(self):
        def command(*argv):
            return export.commands(argv[0], export.options(list(argv)))[0]

        with patch.dict(os.environ, {"avd": "test", "wait": "0", "headless": "true"}, clear=True):
            self.assertEqual(command("emulator-start"),
                             ("android-start-emulator", {"avd": "test", "waitSecs": 0, "headless": True}))
        with patch.dict(os.environ, clear=True):
            self.assertEqual(command("check"), ("android-status", {}))
            self.assertEqual(command("licenses")[1], {"accept": False})
            self.assertEqual(command("licenses", "--accept")[1], {"accept": True})
            self.assertEqual(command("avd-create"), ("android-create-avd", {}))
            self.assertEqual(command("avd-create", "Pixel", "--page-16k"),
                             ("android-create-avd", {"name": "Pixel", "page16k": True}))
            self.assertEqual(command("page-image-install"), ("android-install-page-image", {}))
            bundle = {"bundle": str(Path("My Game.aab").resolve())}
            self.assertEqual(command("listing", "My Game.aab"), ("android-listing", bundle))
            self.assertEqual(command("symbolize", "My Game.aab", "crash log.txt"),
                             ("android-symbolize", {**bundle, "log": str(Path("crash log.txt").resolve())}))
            self.assertEqual(command("capture", "My Game.aab", "test"),
                             ("android-capture", {**bundle, "device": "test"}))
            self.assertEqual(command("check-listing", "My Listing"),
                             ("android-check-listing", {"folder": str(Path("My Listing").resolve())}))
            self.assertEqual(command("logcat"), ("android-logcat", {}))
            self.assertEqual(command("install", "a b.apk", "org.pond", "test")[1],
                             {"apk": str(Path("a b.apk").resolve()), "app": "org.pond", "device": "test"})
        keys = {"BLOCKLOOM_PLAY_ACCESS_TOKEN": "test", "BLOCKLOOM_ANDROID_STORE_PASS": "test"}
        with patch.dict(os.environ, keys, clear=True):
            self.assertNotIn("BLOCKLOOM_PLAY_ACCESS_TOKEN", export.child_env(True))
            self.assertIn("BLOCKLOOM_ANDROID_STORE_PASS", export.child_env(True))
            self.assertNotIn("BLOCKLOOM_ANDROID_STORE_PASS", export.child_env())

    def test_registration_proof_takes_file_paths_and_an_explicit_fingerprint(self):
        argv = ["registration", "--app", "org.studio.game", "--keystore", "eligible key.jks",
                "--alias", "signing", "--certificate-sha256", "01" * 32,
                "--snippet", "snippet.txt", "--out", "proof.apk"]
        parsed = export.options(argv)
        command, = export.commands(parsed["mode"], parsed)
        self.assertEqual(command, ("android-registration", {
            "app": "org.studio.game", "alias": "signing", "certificateSha256": "01" * 32,
            "keystore": str(Path("eligible key.jks").resolve()),
            "snippet": str(Path("snippet.txt").resolve()), "path": str(Path("proof.apk").resolve())}))

    def test_installed_cli_and_just_arguments_are_equivalent(self):
        env = {"project": "Game Folder", "out": "some output", "x64": "true", "packs": "true"}
        with patch.dict(os.environ, env, clear=True):
            recipe = export.options(["play"])
        with patch.dict(os.environ, clear=True):
            standalone = export.options(["play", env["project"], "--out", env["out"], "--x64", "--asset-packs"])
            interpreted = export.options(["apk", "my game", "--vm"])
        self.assertEqual(recipe, standalone)
        self.assertFalse(export.commands("apk", interpreted)[-1][1]["fast"])

    def test_commands_preserve_paths_and_do_not_forward_credentials(self):
        env = {"project": "A space", "out": "my games", "x64": "true", "triple": "x86_64-linux-android",
               "bundle": "my games/My Game.aab", "device": "emulator-5554",
               "BLOCKLOOM_ANDROID_STORE_PASS": "do-not-forward"}
        project, build = export.commands("play", env)
        self.assertEqual(project, ("open-project", {"path": str(Path("A space").resolve())}))
        self.assertEqual(build[1], {"path": str(Path("my games").resolve()), "target": "aarch64-linux-android",
                                    "playBundle": True, "playX64": True})
        self.assertEqual(export.commands("test", env), [("android-test-bundle", {
            "bundle": str(Path(env["bundle"]).resolve()), "device": "emulator-5554"})])
        self.assertEqual(export.commands("apk", env)[-1][1]["target"], env["triple"])
        packs = export.options(["play", env["project"], "--asset-packs"])
        self.assertTrue(export.commands("play", packs)[-1][1]["playAssetPacks"])
        with self.assertRaises(ValueError):
            export.commands("play", {**env, "x64": "yes"})
        with self.assertRaises(ValueError):
            export.commands("play", {**env, "asset_packs": "no"})

    def test_smoke_requires_explicit_bundle_target_and_two_frames(self):
        bundle = Path("test.aab")
        with self.assertRaisesRegex(ValueError, "serial"):
            export.smoke("shell", bundle, "app", "")
        frames = {"first_frame": "actors {}", "later_frame": "actors {}"}
        with patch.object(export, "run", return_value=frames) as call, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(export.smoke("shell", bundle, "app", "device"), 0)
            call.assert_called_once_with("shell", "android-smoke", path=str(bundle.resolve()), app="app", device="device")
        with patch.object(export, "run", side_effect=RuntimeError("fatal signal")):
            with self.assertRaisesRegex(RuntimeError, "fatal signal"):
                export.smoke("shell", bundle, "app", "device")


class InternalTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.bundle = Path(scratch.name) / "Game.aab"
        with zipfile.ZipFile(self.bundle, "w") as archive:
            for name in ("base/manifest/AndroidManifest.xml", "base/assets/game.pack",
                         "base/lib/arm64-v8a/libblockloom_runtime.so", "META-INF/MANIFEST.MF",
                         "META-INF/UPLOAD.SF", "META-INF/UPLOAD.RSA"):
                archive.writestr(name, b"fixture")
        self.bundle.with_name("upload-certificate.pem").write_text(ssl.DER_cert_to_PEM_cert(b"fixture"))
        self.report = {"applicationId": "org.blockworked.test", "versionCode": 7,
                       "bundleSha256": play.digest(self.bundle), "abis": ["arm64-v8a"],
                       "uploadCertificateSha256": hashlib.sha256(b"fixture").hexdigest(),
                       "targetSdk": 36, "bundleBytes": self.bundle.stat().st_size,
                       "nativeDebugSymbolsSha256": None, "installTimeAssetPacks": [],
                       "nativePageSize": 16384, "verifiedSplits": 4, "nativeDebugSymbols": []}
        self.bundle.with_name("play-release.json").write_text(json.dumps(self.report))
        self.calls = []
        self.tracks = [{"track": "production", "releases": [{"versionCodes": ["5"], "status": "completed"}]},
                       {"track": "internal", "releases": [{"versionCodes": ["6"], "status": "completed"}]}]
        self.upload = {"versionCode": 7, "sha256": self.report["bundleSha256"]}
        self.error = None

    def call(self, method, path, data=None):
        self.calls.append((method, path, data))
        if self.error and path.endswith(self.error):
            raise RuntimeError("Simulated failure")
        if path.endswith("/edits"):
            return {"id": "123"}
        if path.endswith("/tracks"):
            return {"tracks": self.tracks}
        if path.startswith("/resumable/upload/"):
            self.assertEqual(data, self.bundle)
            return self.upload
        return {}

    def test_default_never_contacts_google_and_checks_identity(self):
        with patch.object(play, "Publisher") as publisher, contextlib.redirect_stdout(io.StringIO()):
            play.main([str(self.bundle)])
            publisher.assert_not_called()
        self.assertEqual(play.check(self.bundle, "org.blockworked.test", 7), self.report)
        for app, code in (("org.wrong", 7), ("org.blockworked.test", 8)):
            with self.assertRaises(ValueError):
                play.check(self.bundle, app, code)
        self.bundle.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum"):
            play.check(self.bundle)

    def test_both_remote_modes_require_expected_package_and_version(self):
        for mode in ("--validate", "--send-internal"):
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                play.main([str(self.bundle), mode])
            with patch.dict(os.environ, {play.TOKEN: ""}), self.assertRaisesRegex(ValueError, "access token"), \
                    contextlib.redirect_stdout(io.StringIO()):
                play.main([str(self.bundle), mode, "--app", "org.blockworked.test", "--version-code", "7"])

    def test_remote_verification_cannot_start_an_edit_with_a_bad_signature(self):
        argv = [str(self.bundle), "--validate", "--app", "org.blockworked.test", "--version-code", "7"]
        env = {play.TOKEN: "test", release.STORE: "unused", release.KEY: "unused"}
        with (patch.dict(os.environ, env), patch.object(play, "submit") as submit,
              patch.object(play.subprocess, "run") as java, contextlib.redirect_stdout(io.StringIO())):
            java.return_value.returncode = 1
            with self.assertRaisesRegex(ValueError, "Signature check"):
                play.main(argv)
            submit.assert_not_called()
            self.assertTrue(set(env).isdisjoint(java.call_args.kwargs["env"]))
            java.return_value.returncode = 0
            play.main(argv)
            self.assertEqual(java.call_args.args[0][:3], ["jarsigner", "-verify", "-strict"])
            self.assertEqual(java.call_args.args[0][-2:], [str(self.bundle.resolve()), "upload"])
            self.assertTrue(set(env).isdisjoint(java.call_args.kwargs["env"]))
            submit.assert_called_once()

    def test_preflight_rejects_mixed_certificates_symbols_and_media(self):
        expected = hashlib.sha256(b"fixture").digest().hex(":").upper()
        play.check(self.bundle, upload_sha256=expected)
        with self.assertRaisesRegex(ValueError, "Unexpected upload key"):
            play.check(self.bundle, upload_sha256="00" * 32)
        self.bundle.with_name("native-debug-symbols.zip").write_bytes(b"wrong")
        for field, value, hint in (
            ("uploadCertificateSha256", "00" * 32, "certificate mismatch"),
            ("nativeDebugSymbolsSha256", "01" * 32, "symbols mismatch"),
            ("installTimeAssetPacks", [{"name": "media1", "files": 1, "bytes": 1}], "pack mismatch"),
            ("verifiedSplits", True, "delivery checks"),
        ):
            self.bundle.with_name("play-release.json").write_text(json.dumps({**self.report, field: value}))
            with self.assertRaisesRegex(ValueError, hint):
                play.check(self.bundle)

    def test_update_review_detects_new_permissions_and_changes_of_identity(self):
        previous = {**self.report, "versionCode": 6, "minSdk": 28, "permissions": [],
                    "abis": ["arm64-v8a", "x86_64"]}
        current = {**self.report, "minSdk": 29, "permissions": ["android.permission.INTERNET"]}
        warnings = play.compare(current, previous)
        self.assertEqual(len(warnings), 3)
        self.assertTrue(any("INTERNET" in w for w in warnings))
        for key, value in (("versionCode", 6), ("applicationId", "org.unknown"),
                           ("targetSdk", 35), ("uploadCertificateSha256", "00" * 32)):
            with self.assertRaises(ValueError):
                play.compare({**current, key: value}, previous)

    def test_upload_resumes_only_from_the_position_play_acknowledges(self):
        path = "/resumable/upload/androidpublisher/v3/applications/app/edits/7/bundles"
        session = path.removeprefix("/resumable") + "?upload_id=session"
        caller = play.Publisher("local-test")
        caller.CHUNK = 4
        self.bundle.write_bytes(b"abcdefghij")
        responses = [
            (200, {"location": f"https://{play.PUBLISHER}{session}"}, b""),
            (308, {"range": "bytes=0-3"}, b""),
            OSError("connection interrupted"),
            (503, {}, b""),
            (308, {"range": "0-5"}, b""),
            (200, {}, b'{"versionCode":7}'),
        ]
        with patch.object(caller, "_request", side_effect=responses) as send, patch.object(play.time, "sleep") as wait:
            result = caller("POST", path + "?uploadType=resumable", self.bundle)
            self.assertEqual(result, {"versionCode": 7})
            self.assertEqual(wait.call_count, 2)
        start, *chunks = [call.args for call in send.call_args_list]
        self.assertEqual(start[-1]["X-Upload-Content-Length"], "10")
        for host, verb, url, body, headers in chunks:
            self.assertEqual((host, verb, url), (play.PUBLISHER, "PUT", session))
            self.assertEqual(int(headers["Content-Length"]), len(body))
        self.assertEqual([(row[3], row[4]["Content-Range"]) for row in chunks], [
            (b"abcd", "bytes 0-3/10"), (b"efgh", "bytes 4-7/10"), (b"", "bytes */10"),
            (b"", "bytes */10"), (b"ghij", "bytes 6-9/10")])

    def test_upload_rejects_another_origin_bad_ranges_and_an_endless_retry(self):
        caller = play.Publisher("local-test")
        path = "/resumable/upload/androidpublisher/v3/applications/app/edits/7/bundles"
        for url in ["", "http://" + play.PUBLISHER + path + "?upload_id=1",
                    "https://example.org" + path + "?upload_id=1",
                    f"https://{play.PUBLISHER}/other?upload_id=1"]:
            with patch.object(caller, "_request", return_value=(200, {"location": url}, b"")) as send:
                with self.assertRaisesRegex(RuntimeError, "session URL"):
                    caller("POST", path + "?uploadType=resumable", self.bundle)
                self.assertEqual(send.call_count, 1)
        for response in [(308, {"range": "bytes=1-2"}, b""), (308, {"range": "0-9"}, b""),
                         (308, {}, b""), (503, {}, b"")]:
            with patch.object(caller, "_request", return_value=response) as send, patch.object(play.time, "sleep"):
                with self.assertRaises(RuntimeError):
                    caller._transfer(io.BytesIO(b"abcd"), 4, play.PUBLISHER, "/upload")
                self.assertLessEqual(send.call_count, 6)

    def test_validation_never_commits_and_discards_its_edit(self):
        play.submit(self.call, self.bundle, self.report, False)
        self.assertTrue(self.calls[-2][1].endswith(":validate"))
        self.assertEqual(self.calls[-1][:2], ("DELETE", "/androidpublisher/v3/applications/org.blockworked.test/edits/123"))
        self.assertFalse(any(path.endswith(":commit") for _, path, _ in self.calls))

    def test_only_replaces_the_existing_internal_track(self):
        for track in ("qa", "internal"):
            self.calls.clear()
            self.tracks[-1]["track"] = track
            play.submit(self.call, self.bundle, self.report, True, "New levels", "en-US")
            self.assertEqual([method for method, _, _ in self.calls], ["POST", "GET", "POST", "PUT", "POST", "POST"])
            self.assertTrue(self.calls[2][1].endswith("/123/bundles?uploadType=resumable"))
            self.assertTrue(self.calls[3][1].endswith("/123/tracks/" + track))
            release, = self.calls[3][2]["releases"]
            self.assertEqual(release, {"status": "completed", "versionCodes": ["7"],
                                       "releaseNotes": [{"language": "en-US", "text": "New levels"}]})
            self.assertTrue(self.calls[-2][1].endswith(":validate"))
            self.assertTrue(self.calls[-1][1].endswith(":commit"))

    def test_xr_requires_its_own_loader_manifest_and_dedicated_track(self):
        xr = {**self.report, "androidXr": True}
        self.bundle.with_name("play-release.json").write_text(json.dumps(xr))
        with self.assertRaisesRegex(ValueError, "XR configuration"):
            play.check(self.bundle)
        with self.assertRaisesRegex(ValueError, "same Play track"):
            play.compare(xr, self.report)
        with self.assertRaisesRegex(ValueError, "internal track"):
            play.submit(self.call, self.bundle, xr, True)
        self.assertFalse(any(method == "PUT" for method, _, _ in self.calls))
        self.calls.clear()
        self.tracks.append({"track": "android_xr:qa"})
        play.submit(self.call, self.bundle, xr, True)
        track, = [data["track"] for method, _, data in self.calls if method == "PUT"]
        self.assertEqual(track, "android_xr:qa")

    def test_refuses_ambiguous_missing_draft_or_stale_tracks(self):
        for tracks in [self.tracks[:1], self.tracks + [{"track": "qa"}],
                       [{"track": "internal", "releases": [{"status": "draft"}]}],
                       [{"track": "internal", "releases": [{"status": "completed", "versionCodes": ["7"]}]}]]:
            self.tracks = tracks
            self.calls.clear()
            with self.assertRaises(ValueError):
                play.submit(self.call, self.bundle, self.report, True)
            self.assertEqual([method for method, _, _ in self.calls], ["POST", "GET", "DELETE"])

    def test_invalid_upload_and_server_errors_discard_edit(self):
        for error in ("/tracks", "uploadType=resumable", ":validate", None):
            self.error = error
            if error is None:
                self.upload["sha256"] = "wrong"
            self.calls.clear()
            with self.assertRaises((ValueError, RuntimeError)):
                play.submit(self.call, self.bundle, self.report, True)
            self.assertEqual(self.calls[-1][0], "DELETE")
            self.assertFalse(any(path.endswith(":commit") for _, path, _ in self.calls))


if __name__ == "__main__":
    unittest.main()

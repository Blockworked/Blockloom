#!/usr/bin/env python3
"""Exercise a release editor, both network modes and signing with a disposable key."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import zipfile


STORE = "BLOCKLOOM_ANDROID_STORE_PASS"
KEY = "BLOCKLOOM_ANDROID_KEY_PASS"
RULES = "base/assets/.blockloom/build/wasm32-unknown-unknown/rules.wasm"


def without_secrets(env):
    return {k: v for k, v in env.items() if k not in (STORE, KEY, "BLOCKLOOM_PLAY_ACCESS_TOKEN")}


def invoke(shell, commands, env, fail=False):
    data = "".join(f"{name} {json.dumps(args)}\n" for name, args in commands)
    process = subprocess.run([shell, "--no-state"], cwd=shell.parent, env=env, input=data.encode(),
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for name in (STORE, KEY):
        if env.get(name) and env[name].encode() in process.stdout + process.stderr:
            raise RuntimeError(f"Signing credential exposed in the log: check {name}")
    replies = [json.loads(line) for line in process.stdout.splitlines()]
    if len(replies) != len(commands):
        raise RuntimeError(f"Expected {len(commands)} replies, received {len(replies)}")
    for (name, _), reply in zip(commands, replies):
        if not reply["ok"] and (not fail or reply is not replies[-1]):
            raise RuntimeError(f"{name} failed: {reply['error']}")
    if (process.returncode != 0) != fail or replies[-1]["ok"] == fail:
        raise RuntimeError(f"Unexpected exit status {process.returncode} from {commands[-1][0]}")
    return replies[-1]["error" if fail else "result"]


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_bundle(result, package, network, abis, key, tally=None, c_script=False):
    bundle = Path(result["binary"])
    report = json.loads(bundle.with_name("play-release.json").read_bytes())
    assert result["signed"] == "release" and bundle.suffix == ".aab"
    assert Path(result["archive"]).is_file()
    assert report["bundleSha256"] == digest(bundle)
    summary = result["play"]
    assert summary["applicationId"] == package and summary["versionCode"] == 7
    for field in ("uploadCertificateSha256", "estimatedDownloadBytes", "verifiedSplits", "abis", "permissions"):
        assert summary[field] == report[field], field
    certificate = bundle.with_name("upload-certificate.pem").read_text(encoding="ascii")
    der = ssl.PEM_cert_to_DER_cert(certificate)
    assert hashlib.sha256(der).hexdigest() == report["uploadCertificateSha256"]
    assert b"PRIVATE KEY" not in certificate.encode("ascii")
    assert report["applicationId"] == package and report["versionCode"] == 7
    assert report["targetSdk"] == 36 and report["minSdk"] == 29
    assert report["orientation"] == ("Landscape" if network else "Portrait")
    assert report["keepScreenOn"] == network and report["allowBackup"] is False
    assert report["abis"] == abis and report["nativePageSize"] == 16384
    for name in ("scriptAbi", "logicAbi", "gamePack", "pluginAbi"):
        assert report["playerVersions"][name] > 0
    assert report["verifiedSplits"] >= 2 and report["estimatedDownloadBytes"]["max"] > 0
    base = report["estimatedBaseDownloadBytes"]
    assert 0 < base["min"] <= base["max"]
    if network:
        assert base["max"] < report["estimatedDownloadBytes"]["max"]
    else:
        assert base == report["estimatedDownloadBytes"]
    assert report["permissions"] == (["android.permission.INTERNET"] if network else [])
    symbols = bundle.with_name("native-debug-symbols.zip")
    assert report["nativeDebugSymbolsSha256"] == digest(symbols)
    assert bundle.with_name("play-icon.png").read_bytes()[16:24] == (512).to_bytes(4, "big") * 2
    with zipfile.ZipFile(bundle) as archive, zipfile.ZipFile(symbols) as debug:
        manifest = archive.read("base/manifest/AndroidManifest.xml")
        assert (b"android.permission.INTERNET" in manifest) == network
        pack = archive.read("base/assets/game.pack")
        assert key.name.encode() not in pack and b"test-upload" not in pack
        game = json.loads(pack)
        assert ("multiplayer_content" in game) == network
        android = game["project"]["android"]
        assert android["orientation"] == report["orientation"]
        assert android.get("keep_screen_on", False) == network and android["allow_backup"] is False
        assert "base/assets/.blockloom/release" in archive.namelist()
        assert archive.read("base/assets/Blockloom-LICENSE.txt").startswith(b"GNU AFFERO")
        assert any(name.startswith("base/res/mipmap-anydpi") and name.endswith("ic_launcher.xml")
                   for name in archive.namelist())
        if network:
            assert archive.read(RULES).startswith(b"\0asm")
            if c_script:
                assert archive.read("base/assets/.blockloom/build/guest/signal.wasm").startswith(b"\0asm")
            if tally:
                assert archive.read("base/assets/plugins/com.example.tally/portable/tally.wasm") == tally.read_bytes()
            pack, = report["installTimeAssetPacks"]
            assert pack["files"] >= 1
            assert archive.read(pack["name"] + "/assets/assets/test.png") == icon().read_bytes()
            assert "base/assets/assets/test.png" not in archive.namelist()
        else:
            assert not report["installTimeAssetPacks"]
        for abi in abis:
            entry = f"{abi}/libblockloom_runtime.so"
            assert f"base/lib/{entry}" in archive.namelist()
            assert report["nativeBuildIds"][entry]
            assert entry in debug.namelist()
            embedded = "BUNDLE-METADATA/com.android.tools.build.debugsymbols/" + entry + ".sym"
            assert archive.getinfo(embedded).CRC == debug.getinfo(entry).CRC
            for library in ("libc++_shared.so", "libobserver.so", "libblockloom_logic.so"):
                assert (f"base/lib/{abi}/{library}" in archive.namelist()) == network, library
            if network:
                for library in ("libobserver.so", "libblockloom_logic.so"):
                    assert report["nativeBuildIds"][f"{abi}/{library}"]
                    assert f"{abi}/{library}" in debug.namelist()
                    binary = archive.read(f"base/lib/{abi}/{library}")
                    assert b"projects, with spaces" not in binary, f"local project path in {library}"
                    if library == "libobserver.so":
                        assert b"observer.rs" in binary
        assert not any(name.endswith((".jks", ".keystore", ".rs", ".c")) for name in archive.namelist())
    subprocess.run([sys.executable, Path(__file__).with_name("play-internal.py"), bundle,
                    "--verify-signature", "--app", package, "--version-code", "7", "--upload-sha256",
                    report["uploadCertificateSha256"]], env=without_secrets(os.environ), check=True)
    print(f"{bundle.name}  {report['verifiedSplits']} splits  {report['bundleBytes']} bytes", flush=True)
    return bundle


def test_delivery(bundle, abis, jar, sdk):
    """Inspect device selections without requiring a connected phone or a signing key."""
    with tempfile.TemporaryDirectory(dir=bundle.parent) as temp, zipfile.ZipFile(bundle) as archive:
        work = Path(temp)
        env = without_secrets(os.environ)
        env.update(HOME=temp, ANDROID_USER_HOME=temp)
        java = ["java", f"-Duser.home={temp}", "-jar", str(jar)]
        aapt = Path(sdk) / "build-tools/36.0.0" / ("aapt2.exe" if os.name == "nt" else "aapt2")
        apks = work / "variants.apks"
        subprocess.run([*java, "build-apks", f"--bundle={bundle}", f"--output={apks}",
                        f"--aapt2={aapt}"], env=env, check=True)
        assets = {f.filename.split("/", 1)[1]: f.CRC for f in archive.infolist()
                  if "/assets/" in f.filename and not f.is_dir()}
        for abi in abis:
            libs = {f.filename.removeprefix("base/"): f.CRC for f in archive.infolist()
                    if f.filename.startswith(f"base/lib/{abi}/") and not f.is_dir()}
            assert libs and "assets/game.pack" in assets
            for api in (29, 36):
                spec = work / "device.json"
                spec.write_text(json.dumps({"supportedAbis": [abi], "supportedLocales": ["en-US"],
                                            "screenDensity": 420, "sdkVersion": api}), encoding="utf-8")
                folder = work / f"{abi}-{api}"
                subprocess.run([*java, "extract-apks", f"--apks={apks}", f"--output-dir={folder}",
                                f"--device-spec={spec}"], env=env, check=True)
                delivered = {}
                config = 0
                for path in folder.glob("*.apk"):
                    xml = subprocess.check_output([aapt, "dump", "xmltree", path,
                                                   "--file", "AndroidManifest.xml"], env=env)
                    if match := re.search(rb":configChanges\([^)]*\)=(0x[\da-fA-F]+)", xml):
                        config = int(match[1], 16)
                    with zipfile.ZipFile(path) as split:
                        for entry in split.infolist():
                            if entry.filename.startswith(("lib/", "assets/")) and not entry.is_dir():
                                assert entry.filename not in delivered, (abi, api, entry.filename)
                                delivered[entry.filename] = entry.CRC
                # A system overlay or font scale change must not tear down NativeActivity.
                assert config & 0xC0000000 == 0xC0000000, (abi, api, hex(config))
                expected = {**assets, **libs}
                assert delivered.keys() == expected.keys(), (abi, api, delivered.keys() ^ expected.keys())
                for name, checksum in expected.items():
                    assert delivered[name] == checksum, (abi, api, name)
                shutil.rmtree(folder)
                print(f"Verified {abi} API {api} delivery of {len(libs)} libraries and {len(assets)} assets", flush=True)


def test_symbols(shell, env, root, bundle, ndk):
    report = json.loads(bundle.with_name("play-release.json").read_bytes())
    binary = root / "player.so"
    log = root / "native crash.txt"
    lines = ["device details stay private"]
    nm = "llvm-nm.exe" if os.name == "nt" else "llvm-nm"
    tool = next((Path(ndk) / "toolchains/llvm/prebuilt").glob("*/bin/" + nm))
    clean = without_secrets(env)
    with zipfile.ZipFile(bundle) as archive:
        for index, abi in enumerate(report["abis"]):
            entry = f"{abi}/libblockloom_runtime.so"
            with archive.open("base/lib/" + entry) as lib, binary.open("wb") as out:
                shutil.copyfileobj(lib, out)
            symbols = subprocess.check_output([tool, "-DP", "--defined-only", binary], text=True, env=clean)
            pc = next(name.split()[2] for name in symbols.splitlines() if name.startswith("ANativeActivity_onCreate "))
            identity = report["nativeBuildIds"][entry]
            lines.append(f"DEBUG: #{index:02} pc {pc} /private/base.apk!{entry} (BuildId: {identity})")
    log.write_text("\n".join(lines))
    args = [("android-symbolize", {"bundle": str(bundle), "log": str(log)})]
    text = invoke(shell, args, clean)
    assert text.count("ANativeActivity_onCreate") == len(report["abis"])
    assert "private" not in text and all(abi in text for abi in report["abis"])
    log.write_text(lines[-1].replace(identity, "00" * 20))
    assert "BuildId" in invoke(shell, args, clean, fail=True)


def icon():
    return Path(__file__).resolve().parent.parent / "res/icons/blockloom.png"


def test_device(shell, env, status, serial):
    if not serial:
        return None
    devices = invoke(shell, [("android-device-status", {})], env)
    device = next((row for row in devices if row["serial"] == serial and row["state"] == "device"), None)
    if not device or device["api_level"] < 29:
        raise ValueError("Device unavailable: select an authorized Android 10 or newer test device")
    triples = {"arm64-v8a": "aarch64-linux-android", "x86_64": "x86_64-linux-android"}
    target = next((triples[abi] for abi in device["abis"] if abi in triples), None)
    if not target:
        raise ValueError("Unsupported device: use arm64-v8a or x86_64")
    print(f"{serial}  API {device['api_level']}  {target}  page size {device['page_size']}", flush=True)
    adb = Path(status["sdk_path"]) / "platform-tools" / ("adb.exe" if os.name == "nt" else "adb")
    return adb, serial, target


def test_registration(shell, env, package, bundle, key, root):
    report = json.loads(bundle.with_name("play-release.json").read_bytes())
    snippet = root / "private keys/adi-registration.properties"
    snippet.write_bytes(b"sample=" + secrets.token_hex(20).encode() + b"\r\n")
    proof = snippet.with_name("proof.apk")
    args = {"app": package, "alias": "test-upload", "keystore": str(key),
            "snippet": str(snippet), "path": str(proof), "certificateSha256": "0" * 64}
    reason = invoke(shell, [("android-registration", args)], env, fail=True)
    assert "certificate mismatch" in reason and not proof.exists(), reason
    args["certificateSha256"] = report["uploadCertificateSha256"]
    result = invoke(shell, [("android-registration", args)], env)
    assert Path(result) == proof and not list(proof.parent.glob(".registration-*"))
    with zipfile.ZipFile(proof) as archive:
        assert archive.read("assets/" + snippet.name) == snippet.read_bytes()
        assert not any(name.startswith(("lib/", "classes")) for name in archive.namelist())
        assert "assets/game.pack" not in archive.namelist()
        assert package.encode("utf-16le") in archive.read("AndroidManifest.xml")
    original = digest(proof)
    reason = invoke(shell, [("android-registration", args)], env, fail=True)
    assert "choose a new" in reason and digest(proof) == original
    print("Verified the registration APK, its signing identity and overwrite guard", flush=True)


class Sample:
    def __init__(self, shell, env, device, package):
        self.shell = shell
        self.env = without_secrets(env)
        self.adb, self.serial, _ = device
        self.package = package
        self.pid = None

    def command(self, *args):
        return subprocess.check_output([self.adb, "-s", self.serial, *args],
                                       env=self.env, text=True, timeout=30)

    def installed(self):
        packages = self.command("shell", "pm", "list", "packages", self.package)
        return f"package:{self.package}" in packages.splitlines()

    def __enter__(self):
        if self.installed():
            raise RuntimeError("Test package already exists: select a fresh test device")
        return self

    def __exit__(self, *_):
        if self.installed():
            self.command("uninstall", self.package)
            if self.installed():
                raise RuntimeError(f"Could not remove sample: uninstall {self.package} on {self.serial}")

    def launch(self, path):
        request = {"path": str(path), "app": self.package, "device": self.serial}
        result = invoke(self.shell, [("android-smoke", request)], self.env)
        assert result["first_frame"] and result["later_frame"]
        self.pid = self.command("shell", "pidof", self.package).strip()
        assert self.pid.isdecimal()
        print(f"Verified two game frames for {path.name} on {self.serial}", flush=True)

    def key(self, key):
        # Limit input to the sample on the selected, unlocked test device.
        windows = self.command("shell", "dumpsys", "window")
        focused = (line for line in windows.splitlines() if line.strip().startswith("mCurrentFocus="))
        if not any(word.startswith(self.package + "/") for line in focused for word in line.split()):
            raise RuntimeError(f"Test game lost focus: keep {self.serial} unlocked during the test")
        flags = () if key == "HOME" else ("--longpress",)
        self.command("shell", "input", "keyevent", *flags, "KEYCODE_" + key)

    def marker(self, marker, seconds=10, count=1):
        end = time.monotonic() + seconds
        while True:
            log = self.command("logcat", "-d", "-v", "raw", "--pid", self.pid, "-s", "BlockloomUpgrade:I")
            if log.splitlines().count(marker) >= count:
                return True
            if time.monotonic() >= end:
                return False
            time.sleep(0.4)

    def saved_state(self, marker, tally, c_script):
        assert self.marker(marker), f"Missing {marker} from the game script"
        assert self.marker("rules ready"), "No broadcast from the game system"
        if c_script:
            assert self.marker("signal ready"), "No broadcast from the C guest"
        if tally:
            assert self.marker("tally changed"), "No event from the packaged portable plugin"

    def replace_task(self):
        # NEW_TASK | CLEAR_TASK can create the next activity before destroying the last.
        previous = self.pid
        self.command("shell", "am", "start", "-W", "-f", "0x10008000", "-n",
                     self.package + "/android.app.NativeActivity")
        end = time.monotonic() + 30
        while True:
            try:
                current = self.command("shell", "pidof", self.package).strip()
            except subprocess.CalledProcessError:
                current = ""
            if current.isdecimal() and current != previous:
                break
            if time.monotonic() >= end:
                raise RuntimeError("Game task did not restart: check the selected device's activity log")
            time.sleep(0.4)
        self.pid = current
        crash = self.command("logcat", "-d", "-b", "crash", "-v", "raw", "--pid", previous)
        if any(tag in crash for tag in ("Fatal signal", "FATAL EXCEPTION", "Abort message:")):
            raise RuntimeError("Game crashed during task replacement: check the old process in logcat")

    def play_together(self, other, bundle):
        with Sample(self.shell, self.env, other, self.package) as guest:
            guest.launch(bundle)
            self.key("H")
            assert self.marker("hosting"), "The sample failed to open a LAN session"
            for visit in (1, 2):
                if visit == 2:
                    guest.command("shell", "am", "start", "-W", "-n",
                                  self.package + "/android.app.NativeActivity")
                for _ in range(5):
                    time.sleep(2)
                    guest.key("J")
                    if self.marker("second joined", seconds=3, count=visit):
                        break
                else:
                    raise RuntimeError("Guest did not join: check discovery and UDP on the isolated test network")
                assert self.marker("guest spawned", count=visit), "Player 2 never entered the arena"
                for _ in range(3):
                    guest.key("DPAD_RIGHT")
                    if self.marker("guest moved", seconds=3, count=visit):
                        break
                else:
                    if not self.marker("guest input", seconds=0, count=visit):
                        raise RuntimeError("No Player 2 input on the host: check guest controls and replication")
                    raise RuntimeError("No Player 2 motion on the host: check the character motor")
                guest.key("HOME")
                assert self.marker("second left", count=visit), "Backgrounding did not release Player 2"
                print(f"Verified LAN join, movement and background disconnect on visit {visit}", flush=True)


def test_startup(shell, env, device, binary, package, update=None, tally=None, peer=None, c_script=False):
    with Sample(shell, env, device, package) as game:
        game.launch(binary)
        if update:
            game.saved_state("new game", tally, c_script)
            game.launch(update)
            game.saved_state("save restored", tally, c_script)
            print("Upgraded the same package from version 7 to 8 and restored its saved variable", flush=True)
            print("Verified Rust and prebuilt WebAssembly game systems", flush=True)
            game.replace_task()
            assert game.marker("save restored", seconds=120), "Missing save in the replacement activity"
            print("Verified a fresh game process and save after Android task replacement", flush=True)
            if peer:
                game.play_together(peer, update)


def install_tally(shell, env, root, reopen, wasm):
    package = root / "plugins/com.example.tally"
    shutil.copytree(Path(__file__).resolve().parent.parent / "plugins/examples/tally/package", package)
    (package / "portable").mkdir(exist_ok=True)
    shutil.copy2(wasm, package / "portable/tally.wasm")
    clean = without_secrets(env)
    invoke(shell, [("plugin-seal", {"path": str(package)}), reopen,
                   ("plugin-install", {"id": "com.example.tally", "source": f"path:{package}"})], clean)


def install_scripts(shell, env, reopen, c_script):
    rules = invoke(shell, [reopen, ("create-system", {"id": "rules"})], env)
    source = """
use blockloom::*;
fn start(game: &System) { game.broadcast("rules"); }
blockloom::export_system!(start = start);
"""
    invoke(shell, [reopen, ("write-text-asset", {"path": rules["path"], "text": source})], env)
    if c_script:
        actor = invoke(shell, [reopen, ("add-actor", {"shape": "Rect", "name": "Signal"})], env)
        path = invoke(shell, [reopen, ("create-script", {"actorId": actor, "language": "c"})], env)
        code = """
#include "blockloom.h"
BL_EXPORT("blockloom_script_abi") u32 abi(void) { return BL_ABI_VERSION; }
BL_EXPORT("blockloom_script_start") void start(i32 ctx, i32 api) {
    bl_enter(ctx);
    bl_broadcast("signal");
}
BL_EXPORT("blockloom_script_tick") void tick(i32 ctx, i32 api, float dt) {}
BL_EXPORT("blockloom_script_event")
void event(i32 ctx, i32 api, i32 kind, double a, double b, double c, double d) {}
"""
        invoke(shell, [reopen, ("write-text-asset", {"path": path, "text": code})], env)


def check_xr(shell, env, projects, output, key):
    name = "Immersive"
    create = {"name": name, "location": str(projects), "mode": "ThreeD", "sample": "vr-co-op"}
    settings = {"applicationId": "org.blockworked.exporttest.immersive", "headset": True,
                "keystore": str(key), "keyAlias": "test-upload", "roomSurfaces": True}
    invoke(shell, [("create-project", create), ("set-android-settings", settings)], env)
    reopen = ("open-project", {"path": str(projects / name)})
    target = {"path": str(output), "target": "aarch64-linux-android", "playBundle": True, "playX64": True}
    error = invoke(shell, [reopen, ("build-game", target)], env, fail=True)
    assert "room surfaces" in error, error
    result = invoke(shell, [reopen, ("set-android-settings", {"roomSurfaces": False}),
                            ("build-game", target)], env)
    assert result["play"]["androidXr"] and result["play"]["targetSdk"] == 36
    bundle = Path(result["binary"])
    with zipfile.ZipFile(bundle) as archive:
        manifest = archive.read("base/manifest/AndroidManifest.xml")
        assert b"android.hardware.xr.input.controller" in manifest
        assert b"oculus" not in manifest and b"USE_SCENE" not in manifest
        assert b"android.permission.INTERNET" in manifest
        for abi in ("arm64-v8a", "x86_64"):
            assert f"base/lib/{abi}/libopenxr_loader.so" in archive.namelist()
    subprocess.run([sys.executable, str(Path(__file__).with_name("play-internal.py")),
                    str(bundle), "--app", settings["applicationId"], "--verify-signature"],
                   env=without_secrets(env), check=True)
    error = invoke(shell, [("android-listing", {"bundle": str(bundle)})], env, fail=True)
    assert "XR listing" in error, error
    quest = {"path": str(output), "target": "aarch64-linux-android"}
    apk = invoke(shell, [reopen, ("set-android-settings", {"roomSurfaces": True}),
                         ("build-game", quest)], env)
    assert apk["signed"] == "release" and bundle.is_file()
    with zipfile.ZipFile(apk["binary"]) as archive:
        assert "lib/arm64-v8a/libopenxr_loader.so" in archive.namelist()
        manifest = archive.read("AndroidManifest.xml")
        for feature in ("com.oculus.permission.USE_SCENE", "android.hardware.vr.headtracking"):
            assert any(feature.encode(codec) in manifest for codec in ("utf-16-le", "utf-8"))
        assert all("android.software.xr.api.openxr".encode(codec) not in manifest
                   for codec in ("utf-16-le", "utf-8"))
    print("Signed Android XR bundle, Quest APK and loader checks passed")


def check_engine_kit(shell, env, projects, output, key, kit, ndk, device):
    """Exercise a packaged native validator and build the same project for both Android ABIs."""
    src = kit / "src"
    sample = Path(__file__).resolve().parents[1] / "plugins/voxel/samples/signed-dock"
    plugin = projects.parent / "voxel"
    shutil.copytree(src / "plugins/voxel/package", plugin)
    shutil.copy2(src / "LICENSE", plugin)
    shutil.copytree(src / "plugins/voxel/src", plugin / "engine/src")
    env = {**env, "BLOCKLOOM_ENGINE_KIT": str(kit), "CARGO_NET_OFFLINE": "true"}
    clean = without_secrets(env)
    invoke(shell, [("plugin-seal", {"path": str(plugin)})], clean)
    project = projects / "Dock"
    setup = subprocess.check_output([sys.executable, "-B", sample / "setup.py", projects, "--shell", shell,
                                     "--package", plugin, "--name", project.name, "--lan"], env=clean)
    host = Path(json.loads(setup)["runtime"]["binary"]).resolve()
    assert host.is_relative_to((kit / "stock").resolve())
    receipt = json.loads(host.with_name("player.json").read_bytes())
    assert receipt["sha256"] == digest(host)

    # The prelinked validator alone cannot build a phone player.
    desktop = projects.parent / "desktop only"
    shutil.copytree(kit / "stock", desktop / "stock")
    reopen = ("open-project", {"path": str(project)})
    target = {"path": str(output), "target": "aarch64-linux-android", "fast": True}
    reason = invoke(shell, [reopen, ("build-game", target)],
                    {**clean, "BLOCKLOOM_ENGINE_KIT": str(desktop)}, fail=True)
    assert "BLOCKLOOM_ENGINE_SOURCE" in reason, reason
    assert not (Path(env["BLOCKLOOM_DATA_DIR"]) / "blockloom/blockloom-debug.keystore").exists()
    assert not output.exists()

    app = "org.blockworked.exporttest.dock.test" + secrets.token_hex(10)
    settings = {"applicationId": app, "versionCode": 7, "versionName": "1.2.0",
                "keystore": str(key), "keyAlias": "test-upload"}
    result = invoke(shell, [reopen, ("set-android-settings", settings),
                            ("build-game", {**target, "playBundle": True, "playX64": True})], env)
    bundle = Path(result["binary"])
    assert result["signed"] == "release" and result["play"]["applicationId"] == app
    assert result["play"]["permissions"] == ["android.permission.INTERNET"]
    subprocess.run([sys.executable, Path(__file__).with_name("play-internal.py"), bundle,
                    "--verify-signature", "--app", app, "--version-code", "7"], env=clean, check=True)
    strip = "llvm-strip.exe" if os.name == "nt" else "llvm-strip"
    tool = next((Path(ndk) / "toolchains/llvm/prebuilt").glob("*/bin/" + strip))
    verify = runpy.run_path(str(sample / "check_export.py"))
    with zipfile.ZipFile(bundle) as archive:
        game = verify["verify_game"](project, lambda name: archive.read("base/assets/" + name))
        assert game["plugin"] == receipt["plugins"]["com.blockworked.voxel"]
        for abi, triple in (("arm64-v8a", "aarch64-linux-android"), ("x86_64", "x86_64-linux-android")):
            entry = f"base/lib/{abi}/libblockloom_runtime.so"
            built = project / ".blockloom/runtime/bin" / triple / "libblockloom_runtime.so"
            with archive.open(entry) as player:
                assert verify["inspect_player"](player, triple) == verify["library_digest"](built, tool)
    print("Verified VOXEL resources and both custom multiplayer players from the offline kit", flush=True)
    if device:
        test_startup(shell, env, device, bundle, app)


def check(shell, players, root, serial=None, tally=None, peer=None, c_script=False, xr=False, engine_kit=None):
    env = {key: value for key, value in without_secrets(os.environ).items()
           if key not in ("BLOCKLOOM_STAGED_SHELL_SOURCE", "BLOCKLOOM_ENGINE_KIT")
           and not key.startswith("BLOCKLOOM_ANDROID_RUNTIME_SO")}
    status = invoke(shell, [("android-status", {})], env)
    if not (status["licenses_accepted"] and status["ready_arm64"] and status["ready_emulator"]):
        raise RuntimeError("Android tools unavailable: check App settings and review the SDK licenses")
    if peer and (not serial or serial == peer):
        raise ValueError("Two devices required: pass different --device and --peer serials")
    device = test_device(shell, env, status, serial)
    other = test_device(shell, env, status, peer)
    # Use an isolated installation with the same accepted SDK and no engine source tree.
    editor = root / "installed editor"
    (editor / "players").mkdir(parents=True)
    shutil.copy2(players / "android-players.json", editor / "players")
    shutil.copy2(shell, editor)
    if c_script:
        kit = Path(__file__).resolve().parent.parent / "blockloom-script-guest"
        for folder in ("c", "templates"):
            shutil.copytree(kit / folder, editor / "script-guest" / folder)
    if os.name != "nt":
        rust = shell.parent / "tools/rust/bin/rustc"
        if not rust.is_file():
            rust = env.get("BLOCKLOOM_RUSTC") or "rustc"
        sysroot = subprocess.check_output([rust, "--print", "sysroot"], text=True, env=env).strip()
        (editor / "tools").mkdir()
        (editor / "tools/rust").symlink_to(sysroot, target_is_directory=True)
        env.pop("BLOCKLOOM_RUSTC", None)
    shell = editor / shell.name
    config = root / "data/blockloom/android.json"
    config.parent.mkdir(parents=True)
    config.write_text(json.dumps({name: status[name] for name in ("sdk_path", "ndk_path", "licenses_accepted")}))
    env.update(BLOCKLOOM_DATA_DIR=str(root / "data"), BLOCKLOOM_ENGINE_SOURCE=str(root / "absent"))
    archive, = players.glob("blockloom-android-players-*.zip")
    jar = invoke(shell, [("android-install-players", {"path": str(archive)}),
                         ("android-install-bundletool", {})], env)
    assert invoke(shell, [("android-status", {})], env)["players"]["ok"]
    staged = root / "staged shell" / shell.name
    staged.parent.mkdir()
    shutil.copy2(shell, staged)
    staged_env = {**env, "BLOCKLOOM_STAGED_SHELL_SOURCE": str(shell)}
    if os.name != "nt":
        staged_env["PATH"] = str(staged.parent)
    found = invoke(staged, [("android-status", {})], staged_env)
    assert found["players"]["ok"]
    assert found["rust_arm64"]["ok"] and found["rust_emulator"]["ok"]
    staged.unlink()
    key = root / "private keys/temporary.jks"
    env.update({STORE: " " + secrets.token_hex(24) + " ", KEY: secrets.token_hex(24)})
    invoke(shell, [("android-create-keystore", {"path": str(key), "alias": "test-upload"})], env)
    if os.name != "nt":
        assert key.stat().st_mode & 0o077 == 0
    projects = root / "projects, with spaces"
    output = root / "builds, with spaces"
    if engine_kit:
        engine_env = env.copy()
        if os.environ.get("BLOCKLOOM_RUSTC"):
            engine_env["BLOCKLOOM_RUSTC"] = os.environ["BLOCKLOOM_RUSTC"]
        check_engine_kit(shell, engine_env, projects, output, key, engine_kit.resolve(), status["ndk_path"], device)
    for network in (False, True):
        name = "Co-op" if network else "Solo"
        package = "org.blockworked.exporttest." + ("coop" if network else "solo")
        if device:
            package += ".test" + secrets.token_hex(10)
        create = {"name": name, "location": str(projects), "mode": "TwoD"}
        if network:
            create["sample"] = "lan-co-op"
        settings = {"applicationId": package, "versionCode": 7, "versionName": "1.2.0",
                    "orientation": "Landscape" if network else "Portrait",
                    "allowBackup": False, "keepScreenOn": network,
                    "keystore": str(key), "keyAlias": "test-upload"}
        build = {"path": str(output), "target": "aarch64-linux-android", "fast": network,
                 "playBundle": True, "playX64": network}
        invoke(shell, [("create-project", create), ("set-android-settings", settings)], env)
        reopen = ("open-project", {"path": str(projects / name)})
        if network:
            if tally:
                install_tally(shell, env, root, reopen, tally)
            invoke(shell, [reopen, ("create-variable", {"name": "Visited", "scope": "global"})], env)
            actor = invoke(shell, [reopen, ("add-actor", {"shape": "Rect", "name": "Observer"})], env)
            path = invoke(shell, [reopen, ("create-script", {"actorId": actor})], env)
            broken = ("write-text-asset", {"path": path, "text": 'compile_error!("invalid observer");'})
            diagnostic = invoke(shell, [reopen, broken, ("build-game", build)], env, fail=True)
            assert path in diagnostic and "invalid observer" in diagnostic, diagnostic
            script = """
use blockloom::*;
const WITH_TALLY: bool = __WITH_TALLY__;
const _: () = {
    assert!(option_env!("BLOCKLOOM_ANDROID_STORE_PASS").is_none());
    assert!(option_env!("BLOCKLOOM_ANDROID_KEY_PASS").is_none());
    assert!(option_env!("BLOCKLOOM_PLAY_ACCESS_TOKEN").is_none());
};
fn report(_msg: &std::ffi::CStr) {
    #[cfg(target_os = "android")]
    {
        use std::ffi::c_char;
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(prio: i32, tag: *const c_char, msg: *const c_char) -> i32;
        }
        unsafe { __android_log_write(4, c"BlockloomUpgrade".as_ptr(), _msg.as_ptr()); }
    }
}
fn start(me: &Actor) {
    std::hint::black_box(file!());
    report(if me.variable("Visited") == 42.0 { c"save restored" } else { c"new game" });
    me.set_variable("Visited", 42.0);
    me.save_variable("Visited");
    if WITH_TALLY {
        me.plugin_call("com.example.tally", "add", &[7.into(), "coins".into()]);
    }
}
fn tick(me: &Actor, _: f32) {
    if me.hosting_lan() == Some(true) && me.data("host") == 0.0 {
        me.set_data("host", 1.0);
        report(c"hosting");
    }
    if me.player_connected(2) && me.data("watching") != 0.0 {
        let x = f64::from(me.position_of("Player 2", Axis::X));
        // The join event can still see the parked actor outside the arena walls.
        if x.abs() >= 380.0 { return; }
        if me.data("spawned") == 0.0 {
            me.set_data("spawn", x);
            me.set_data("spawned", 1.0);
            report(c"guest spawned");
        } else if me.data("pressed") == 0.0 && me.player_key_down(2, "right arrow") {
            me.set_data("pressed", 1.0);
            report(c"guest input");
        } else if me.data("pressed") != 0.0 && x > me.data("spawn") + 1.0 {
            me.set_data("watching", 0.0);
            report(c"guest moved");
        }
    }
}
fn event(me: &Actor, event: &Event) {
    if let Event::Message(name) = event {
        if name == "rules" { report(c"rules ready"); }
        if name == "signal" { report(c"signal ready"); }
    }
    if let Event::PlayerJoined(player) = event && me.player_connected(*player) {
        me.say(&format!("Players: {}", me.player_count()));
        if *player == 2 && me.player_count() == 2 {
            me.set_data("watching", 1.0);
            me.set_data("spawned", 0.0);
            me.set_data("pressed", 0.0);
            report(c"second joined");
        }
    }
    if let Event::PlayerLeft(2) = event && me.player_count() == 1 && !me.player_connected(2) {
        report(c"second left");
    }
    if let Event::Plugin { plugin, event, .. } = event
        && plugin == "com.example.tally" && event == "changed"
        && me.plugin_number(plugin, "count", &["coins".into()]) == Some(7.0)
    {
        report(c"tally changed");
    }
}
blockloom::export!(start = start, tick = tick, event = event);
""".replace("__WITH_TALLY__", "true" if tally else "false")
            invoke(shell, [reopen, ("write-text-asset", {"path": path, "text": script})], env)
            install_scripts(shell, env, reopen, c_script)
            shutil.copy2(icon(), projects / name / "assets/test.png")
            build["playAssetPacks"] = True
        result = invoke(shell, [reopen, ("build-game", build)], env)
        abis = ["arm64-v8a", "x86_64"] if network else ["arm64-v8a"]
        bundle = check_bundle(result, package, network, abis, key, tally, c_script)
        test_delivery(bundle, abis, jar, status["sdk_path"])
        if network:
            test_symbols(shell, env, root, bundle, status["ndk_path"])
        prepare = ("android-listing", {"bundle": str(bundle)})
        folder = Path(invoke(shell, [prepare], env))
        assert folder.parent == output.resolve() and (folder / "images/icon.png").is_file()
        (folder / "title.txt").write_text("Custom game title", encoding="utf-8")
        invoke(shell, [prepare], env)
        assert (folder / "title.txt").read_text(encoding="utf-8") == "Custom game title"
        missing = invoke(shell, [("android-check-listing", {"folder": str(folder)})], env, fail=True)
        assert "featureGraphic" in missing and "phoneScreenshots" in missing
        if device and network:
            # Replace the Rust system with its prebuilt module for the upgrade.
            prebuilt = "assets/scripts/prebuilt.wasm"
            with zipfile.ZipFile(bundle) as archive:
                (projects / name / prebuilt).write_bytes(archive.read(RULES))
            invoke(shell, [reopen, ("set-systems", {"systems": [{"id": "rules", "path": prebuilt}]})], env)
            next_version = ("set-android-settings", {"versionCode": 8, "versionName": "1.2.1"})
            updated = Path(invoke(shell, [reopen, next_version, ("build-game", build)], env)["binary"])
            assert bundle.is_file() and updated != bundle
            subprocess.run([sys.executable, str(Path(__file__).with_name("play-internal.py")),
                            str(updated), "--previous", str(bundle), "--version-code", "8", "--verify-signature",
                            "--app", package], env=without_secrets(env), check=True)
            test_startup(shell, env, device, bundle, package, updated, tally, other, c_script)
        if not network:
            test_registration(shell, env, package, bundle, key, root)
            original = digest(bundle)
            reason = invoke(shell, [reopen, ("build-game", build)],
                            {**env, STORE: secrets.token_hex(24)}, fail=True)
            assert "jarsigner" in reason or "password" in reason.lower(), reason
            assert digest(bundle) == original and not list(output.glob(".export-*"))
            if device:
                build["target"] = device[2]
            apk = invoke(shell, [reopen, ("set-android-settings", {"keystore": "", "keyAlias": ""}),
                                 ("build-game", {**build, "playBundle": False})], env)
            assert apk["signed"] == "debug"
            assert not Path(apk["binary"] + ".idsig").exists()
            with zipfile.ZipFile(apk["binary"]) as debug:
                assert "assets/.blockloom/release" not in debug.namelist()
                assert b"android.permission.INTERNET" not in debug.read("AndroidManifest.xml")
            if device:
                test_startup(shell, env, device, Path(apk["binary"]), package)
    if xr:
        check_xr(shell, env, projects, output, key)
    print("Android release smoke test passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    name = "blockloom-shell.exe" if os.name == "nt" else "blockloom-shell"
    parser.add_argument("--shell", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release" / name)
    parser.add_argument("--players", type=Path, default=Path("android-players"))
    parser.add_argument("--tally", type=Path,
                        help="Include blockloom_example_tally.wasm and check its event on device")
    parser.add_argument("--c-script", action="store_true", help="Test a C guest with clang and wasm-ld")
    parser.add_argument("--xr", action="store_true", help="Also check an Android XR bundle with the Khronos loader")
    parser.add_argument("--engine-kit", type=Path, help="Also build a VOXEL multiplayer bundle from this editor's engine folder")
    parser.add_argument("--device", default=os.environ.get("BLOCKLOOM_TEST_DEVICE"),
                        help="Install, launch and remove only the generated samples on this test device")
    parser.add_argument("--peer", default=os.environ.get("BLOCKLOOM_TEST_PEER"),
                        help="Host and join on two unlocked test devices on an isolated LAN")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="blockloom release ") as temp:
        check(args.shell.resolve(), args.players.resolve(), Path(temp), args.device, args.tally,
              args.peer, args.c_script, args.xr, args.engine_kit)

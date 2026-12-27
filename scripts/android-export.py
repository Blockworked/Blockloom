"""Build and test Android games with the Blockloom shell."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys


TOOLS = {
    "check": "android-status",
    "devices": "android-device-status",
    "sdk-install": "android-install-sdk",
    "licenses": "android-accept-licenses",
    "bundletool-install": "android-install-bundletool",
    "page-image-install": "android-install-page-image",
    "players-install": "android-install-players",
    "avd-create": "android-create-avd",
    "emulator-start": "android-start-emulator",
    "emulator-stop": "android-stop-emulator",
    "install": "android-install",
    "logcat": "android-logcat",
    "logcat-tail": "android-logcat-tail",
}


def child_env(signing=False):
    env = os.environ.copy()
    env.pop("BLOCKLOOM_PLAY_ACCESS_TOKEN", None)
    if not signing:
        env.pop("BLOCKLOOM_ANDROID_STORE_PASS", None)
        env.pop("BLOCKLOOM_ANDROID_KEY_PASS", None)
    return env


def commands(action, env):
    if action in TOOLS:
        args = {key: env[key] for key in ("device", "avd", "name", "serial") if env.get(key)}
        if action == "emulator-start":
            if env["headless"] not in ("", "false", "true"):
                raise ValueError("Invalid headless option: use true or false")
            if not 0 <= env["wait"] <= 86400:
                raise ValueError("Invalid boot timeout: use 0 to 86400 seconds")
            args.update(waitSecs=env["wait"], headless=env["headless"] == "true")
        elif action == "avd-create":
            if env.get("page16k", "false") not in ("true", "false"):
                raise ValueError("Invalid page16k option: use true or false")
            if env.get("page16k") == "true":
                args["page16k"] = True
        elif action == "install":
            args.update(apk=str(Path(env["apk"]).resolve()), app=env["app"])
        elif action == "players-install" and env["archive"]:
            args["path"] = str(Path(env["archive"]).resolve())
        elif action == "licenses":
            args["accept"] = env["accept"]
        return [(TOOLS[action], args)]
    if action == "registration":
        return [("android-registration", {
            "app": env["app"], "alias": env["alias"], "certificateSha256": env["certificate_sha256"],
            "snippet": str(Path(env["snippet"]).resolve()), "keystore": str(Path(env["keystore"]).resolve()),
            "path": str(Path(env["out"]).resolve()),
        })]
    if action in ("listing", "test", "capture"):
        args = {"bundle": str(Path(env["bundle"]).resolve())}
        if action != "listing":
            args["device"] = env["device"]
        command = "android-test-bundle" if action == "test" else "android-" + action
        return [(command, args)]
    if action == "check-listing":
        return [("android-check-listing", {"folder": str(Path(env["folder"]).resolve())})]
    if action == "symbolize":
        return [("android-symbolize", {
            "bundle": str(Path(env["bundle"]).resolve()), "log": str(Path(env["log"]).resolve())})]
    project = ("open-project", {"path": str(Path(env["project"]).resolve())})
    if action == "forget":
        return [project, ("android-forget-passwords", {})]
    build = {"path": str(Path(env["out"]).resolve())}
    if action == "play":
        if env["x64"] not in ("true", "false"):
            raise ValueError("Invalid x64 option: use true or false")
        build.update(target="aarch64-linux-android", playBundle=True, playX64=env["x64"] == "true")
        if env.get("asset_packs", "false") not in ("true", "false"):
            raise ValueError("Invalid packs option: use true or false")
        if env.get("asset_packs") == "true":
            build["playAssetPacks"] = True
    elif action == "apk":
        build.update(target=env["triple"])
    else:
        raise ValueError("Unknown action: use apk, play, test or forget")
    if env.get("vm"):
        build["fast"] = False
    return [project, ("build-game", build)]


def run(shell, name, **arguments):
    line = f"{name} {json.dumps(arguments)}"
    process = subprocess.run([shell, "--no-state", "--eval", line],
                             stdout=subprocess.PIPE, env=child_env())
    reply = json.loads(process.stdout)
    if not reply["ok"] or process.returncode:
        raise RuntimeError(reply.get("error", f"{name} failed: check the device connection"))
    return reply["result"]


def smoke(shell, path, app, device):
    if path.suffix.lower() == ".aab" and not device:
        raise ValueError("Missing device: pass the serial for testing a bundle")
    target = {"device": device} if device else {}
    result = run(shell, "android-smoke", path=str(path.resolve()), app=app, **target)
    print("First frame", result["first_frame"][-220:])
    print("Later frame", result["later_frame"][-220:])
    print("android-smoke: PASS")
    return 0


def options(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shell", type=Path, help="Override the path to blockloom-shell")
    modes = parser.add_subparsers(dest="mode", required=True)
    for mode in TOOLS:
        command = modes.add_parser(mode, help=TOOLS[mode])
        if mode == "players-install":
            command.add_argument("archive", nargs="?")
        elif mode == "licenses":
            command.add_argument("--accept", action="store_true", help="Accept the reviewed SDK licenses")
        elif mode == "avd-create":
            command.add_argument("name", nargs="?", default=os.environ.get("name"))
            command.add_argument("--page-16k", dest="page16k", action="store_const", const="true",
                                 default=os.environ.get("page16k", "false"),
                                 help="Use the Android 16 image with 16 KB pages")
        elif mode == "emulator-start":
            command.add_argument("avd", nargs="?", default=os.environ.get("avd"))
            command.add_argument("--wait", type=int, default=os.environ.get("wait") or 300)
            command.add_argument("--headless", action="store_const", const="true",
                                 default=os.environ.get("headless", ""))
        elif mode == "emulator-stop":
            command.add_argument("serial", nargs="?", default=os.environ.get("serial"))
        elif mode in ("logcat", "logcat-tail", "install"):
            if mode == "install":
                command.add_argument("apk", nargs="?", default=os.environ.get("apk"))
                command.add_argument("app", nargs="?", default=os.environ.get("app"))
            command.add_argument("device", nargs="?", default=os.environ.get("device"))
    proof = modes.add_parser("registration", help="Sign a separate proof APK for manual package registration")
    proof.add_argument("--app", required=True, help="Exact application ID in Play Console")
    proof.add_argument("--keystore", required=True, help="Keystore containing the eligible private key")
    proof.add_argument("--alias", required=True)
    proof.add_argument("--certificate-sha256", required=True, help="Eligible public certificate SHA-256 from Play Console")
    proof.add_argument("--snippet", required=True, help="Path to the text file from Play Console outside the game")
    proof.add_argument("--out", required=True, help="New private .apk path outside the game")
    for action in ("play", "apk", "forget"):
        cmd = modes.add_parser(action)
        cmd.add_argument("project", nargs="?", default=os.environ.get("project"))
        if action == "forget":
            continue
        cmd.add_argument("--out", default=os.environ.get("out", "android-dist"))
        cmd.add_argument("--vm", action="store_true", help="Use the block interpreter")
        if action == "play":
            cmd.add_argument("--asset-packs", action="store_const", const="true",
                             default=os.environ.get("packs", "false"),
                             help="Deliver art and audio with Play at install time")
            cmd.add_argument("--x64", action="store_const", const="true", default=os.environ.get("x64", "false"),
                             help="Include the x86_64 player alongside arm64")
        else:
            cmd.add_argument("--triple", default=os.environ.get("triple", "aarch64-linux-android"))
    for action, help_text in [("test", "Install the bundle splits on one authorized device"),
                              ("listing", "Prepare local listing files for this game"),
                              ("capture", "Capture one phone screenshot with the game in front")]:
        cmd = modes.add_parser(action, help=help_text)
        cmd.add_argument("bundle", nargs="?", default=os.environ.get("bundle"))
        if action != "listing":
            cmd.add_argument("device", nargs="?", default=os.environ.get("device"))
    lookup = modes.add_parser("symbolize", help="Look up native game frames in a text crash log")
    lookup.add_argument("bundle", nargs="?", default=os.environ.get("bundle"))
    lookup.add_argument("log", nargs="?", default=os.environ.get("crash_log"))
    listing = modes.add_parser("check-listing", help="Check local listing text and artwork")
    listing.add_argument("folder", nargs="?", default=os.environ.get("folder"))
    checks = modes.add_parser("smoke", help="Launch a game and wait for two frames")
    checks.add_argument("apk", nargs="?", default=os.environ.get("apk"), help="APK or AAB")
    checks.add_argument("app", nargs="?", default=os.environ.get("app"))
    checks.add_argument("device", nargs="?", default=os.environ.get("device", ""))
    args = vars(parser.parse_args(argv))
    for key in ("project", "apk", "bundle", "app", "device", "folder", "log"):
        if key in args and not args[key] and not (key == "device" and args["mode"] not in ("test", "capture")):
            parser.error(f"Missing {key}: check {args['mode']} --help")
    return args


def main():
    args = options(sys.argv[1:])
    name = "blockloom-shell.exe" if os.name == "nt" else "blockloom-shell"
    shell = Path(__file__).resolve().with_name(name)
    if not shell.is_file():
        shell = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release" / name
    shell = (args["shell"] or shell).resolve()
    if not shell.is_file():
        sys.exit("Missing blockloom-shell: build Blockloom or pass --shell with its full path")
    try:
        if args["mode"] == "smoke":
            return smoke(shell, Path(args["apk"]), args["app"], args["device"])
        lines = commands(args["mode"], args)
        if args["mode"] == "symbolize":
            print(run(shell, lines[0][0], **lines[0][1]))
            return 0
    except (RuntimeError, OSError, ValueError) as error:
        sys.exit(str(error))
    data = "".join(f"{name} {json.dumps(args)}\n" for name, args in lines)
    result = subprocess.run([shell, "--no-state"], input=data.encode(),
                            env=child_env(args["mode"] in ("apk", "play", "registration")))
    return result.returncode


if __name__ == "__main__":
    sys.exit(main())

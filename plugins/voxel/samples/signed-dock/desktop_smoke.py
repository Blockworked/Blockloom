#!/usr/bin/env python3
"""Prove installed VOXEL export and two-process save recovery in a fresh profile."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from check_export import desktop, library_digest, require, verify_player
from check_stepper import check
from setup import HERE, add_script, command, op, slot
from stepper import bindings, read, when


def startup(sh, actor):
    actions = {name: steps for name, _, steps in bindings()}
    existing = op("Gt", read("voxel_assembly_id", "chassis"), 0)

    def wait(seconds):
        return {"type": "Wait", "duration": slot(seconds)}

    # Only an already restored chassis can place the stop. Both runs must mount.
    sh("select-actor", actorId=actor)
    add_script(sh, 0, {"type": "WhenStarted"}, wait(0.4),
               when(existing, *actions["Block runner"]), *actions["Build walker"],
               wait(0.6), *actions["Sit on walker"], x=14400)
    sh("save-project")


def wait_for_save(path, lease, alive, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        alive()
        if path.exists():
            state = json.loads(path.read_bytes())
            if state.get("next_lease", 1) == lease + 1:
                args = argparse.Namespace(leases=lease, minimum=-0.1, maximum=0.1,
                                          wall=lease == 2, cut=False)
                print(f"Lease {lease}", check(state, args), flush=True)
                return
        time.sleep(0.2)
    raise TimeoutError(f"No save for lease {lease}: check the startup blocks and runtime log")


def play(sh, save, timeout):
    def alive():
        state = sh("get-state")
        for row in state.get("log", []):
            if row.get("level") == "error":
                raise RuntimeError(row.get("text", str(row)))

    sh("run-project")
    try:
        wait_for_save(save, 1, alive, timeout)
    finally:
        sh("stop-project")


def host(binary, game, env, save, lease, timeout):
    def alive():
        if proc.poll() is not None:
            raise RuntimeError(f"Host exited with {proc.returncode}: check the exported game")

    with subprocess.Popen([binary, "--dedicated", "--game", game, "--bind", "127.0.0.1:0"],
                          env=env, cwd=binary.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as proc:
        try:
            wait_for_save(save, lease, alive, timeout)
            out, _ = proc.communicate("stop\n", timeout=30)
            require(proc.returncode == 0, "Host did not stop cleanly")
            ready = [json.loads(line) for line in out.splitlines() if line.startswith("{")]
            require(any(r.get("event") == "ready" for r in ready), "Missing host ready event")
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


def smoke(root, work, window, timeout):
    editor = root / "editor"
    shell = editor / ("blockloom-shell.exe" if os.name == "nt" else "blockloom-shell")
    manifest, = (editor / "engine/stock").glob("*/player.json")
    kit = json.loads(manifest.read_bytes())
    player = manifest.with_name("blockloom-runtime.exe" if os.name == "nt" else "blockloom-runtime")
    env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(work / "profile"), BLOCKLOOM_RUNTIME="process",
               BLOCKLOOM_ENGINE_SOURCE=str(work / "no-checkout"))
    env["PATH"] = str(editor)
    if os.name == "nt":
        env["PATH"] += os.pathsep + str(Path(os.environ["SYSTEMROOT"]) / "System32")
    for key in ("BLOCKLOOM_ENGINE_KIT", "BLOCKLOOM_RUSTC", "CARGO", "RUSTC"):
        env.pop(key, None)
    args = [sys.executable, "-B", HERE / "setup.py", work, "--package", root / "adapter",
            "--shell", shell, "--name", "Dock test", "--stepper", "--lan", "--camera", "third"]
    result = subprocess.run(args, check=True, env=env, cwd=work,
                            stdout=subprocess.PIPE, text=True, timeout=timeout)
    info = json.loads(result.stdout)
    project = Path(info["project"])
    require(Path(info["runtime"]["binary"]).samefile(player), "Wrong project runtime")
    doc = json.loads((project / "project.blockloom").read_bytes())
    save = work / "profile/blockloom/saves" / (doc["id"] + ".plugins/com.blockworked.voxel/voxel/stepper.json")

    with subprocess.Popen([shell, "--no-state"], cwd=work, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, env=env) as proc:
        def sh(name, **fields):
            return command(proc, name, **fields)

        sh("open-project", path=str(project))
        startup(sh, info["actor"])
        if window:
            play(sh, save, timeout)
        built = sh("build-game", path=str(work / "build"))
        sh("close-project")
    folder = Path(built["dir"])
    proof = desktop(project, folder)
    require(proof["target"] == kit["target"] and library_digest(player, None) == kit["sha256"],
            "Staged player differs from its receipt")
    verify_player(player, folder, proof)
    require(proof["plugin"] == kit["plugins"]["com.blockworked.voxel"], "Wrong VOXEL module")
    print(json.dumps(proof), flush=True)
    binary = folder / ".blockloom-player" if os.name != "nt" else Path(built["binary"])
    if not window:
        host(binary, folder / "game", env, save, 1, timeout)
    host(binary, folder / "game", env, save, 2, timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kit", type=Path, help="Folder with editor and sealed adapter directories")
    parser.add_argument("--play", action="store_true", help="Use the editor's Play command for the first run")
    parser.add_argument("--timeout", type=int, default=180)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="voxel-smoke-") as work:
        smoke(args.kit.resolve(), Path(work).resolve(), args.play, args.timeout)


if __name__ == "__main__":
    main()

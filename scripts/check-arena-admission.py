#!/usr/bin/env python3
"""Refuse mismatched native players and hosts without writing to a stopped match."""

import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess as sp
import tempfile
import time
import uuid


def change(project, case):
    index = project / "project.blockloom"
    saved = json.loads(index.read_text())
    rules = saved["multiplayer"]["cohort"]
    if case == "profile":
        rules["profile"] = "Confirmed"
    elif case == "map":
        rules["arena"]["rows"][1] = "#...########....#"
    elif case == "seed":
        rules["arena"]["seed"] += 1
    elif case == "sluice":
        rules["arena"]["sluice_ticks"] = 18
    elif case == "project":
        saved["id"] = uuid.uuid4().hex
    elif case == "scene":
        entry = saved["scenes"][0]
        path = project / entry["path"]
        scene = json.loads(path.read_text())
        scene["id"] = entry["id"] = saved["default_scene"] = saved["active_scene"] = uuid.uuid4().hex
        path.write_text(json.dumps(scene))
    elif case == "assets":
        (project / "assets/extra.txt").write_text("different content")
    elif case == "plugin":
        (project / "plugins.lock").write_text("{}")
    elif case == "executable":
        return
    else:
        raise ValueError(case)
    index.write_text(json.dumps(saved))


def check(args, root):
    env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(root / "data"))
    env.pop("DISPLAY", None)
    env.pop("WAYLAND_DISPLAY", None)
    game, session = root / "arena", root / "session"
    sp.run([args.runtime, "--cohort-create", game, "rollback", "cooperative"],
           env=env, timeout=30, check=True)
    cases = ["profile", "map", "seed", "sluice", "project", "scene", "assets", "plugin"]
    if args.other_runtime:
        cases.append("executable")
    for case in cases:
        change(shutil.copytree(game, root / case), case)

    def files():
        return {p.name: p.read_bytes() for p in session.iterdir()}

    def refuse(case, action, path, reason):
        player = args.other_runtime if case == "executable" else args.runtime
        result = sp.run([player, action, root / case, path], capture_output=True,
                        text=True, timeout=30, env=env)
        if case == "plugin":
            reason = "plugins are unsupported"
        if result.returncode == 0 or reason not in result.stderr:
            raise AssertionError(f"{case} {action} should refuse with '{reason}'")
        if files() != original:
            raise AssertionError(f"{case} {action} changed the session")

    host = sp.Popen([args.runtime, "--cohort-host", game, session], env=env)
    try:
        deadline = time.monotonic() + 30
        while not (session / "player2.invite").is_file():
            if host.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError("Missing seat invites: check the host log")
            time.sleep(.05)
        original = files()
        for case in cases:
            refuse(case, "--cohort-join", session / "player1.invite", "profiles differ")
            if host.poll() is not None:
                raise AssertionError(f"{case} stopped the host")
    finally:
        if host.poll() is None:
            host.send_signal(signal.SIGINT)
            try:
                host.wait(timeout=10)
            except sp.TimeoutExpired:
                host.kill()
                host.wait()
                raise
    if host.returncode:
        raise RuntimeError("Host did not exit cleanly: check the host log")
    for case in cases:
        refuse(case, "--cohort-host", session, "Incompatible arena checkpoint")
        print(f"{case} refused on join and reopen, session unchanged")
    result = sp.check_output([args.runtime, "--cohort-verify", game, session],
                             env=env, timeout=30)
    if json.loads(result)["state"]["tick"] != 0 or files() != original:
        raise AssertionError("The waiting match must stay at the initial checkpoint")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path,
                        default=Path(__file__).resolve().parents[1] / "target/debug/blockloom-runtime")
    parser.add_argument("--other-runtime", type=Path, help="a different build with the same CLI")
    with tempfile.TemporaryDirectory(prefix="arena-admission-") as temp:
        check(parser.parse_args(), Path(temp))

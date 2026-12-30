#!/usr/bin/env python3
"""Play a linked Material Lock copy twice, starting in an empty editor profile."""

import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import time

import dbus
from layout_evidence import digest
from room_layout import PROPS, accessible, capture, launch, session, xdo

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from material_lock_oracle import replay, snapshot


def exercise(app, bus, out, _player, _scale, reopen):
    home = Path.home()

    def wait(test, why, seconds=30):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            assert app.poll() is None, "Editor closed"
            reply = test()
            if reply:
                return reply
            time.sleep(.15)
        raise TimeoutError(why)

    window = wait(lambda: xdo("search", "--onlyvisible", "--pid", app.pid, check=False),
                  "Waiting for the editor", 60).splitlines()[0]
    xdo("windowfocus", "--sync", window)
    status = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    status.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(True), dbus_interface=PROPS)

    def see(name):
        wait(lambda: any(n["name"] == name for n in accessible(bus)), name, 60)

    def key(name, after=.3):
        assert xdo("getwindowfocus") == window
        xdo("keydown", name)
        time.sleep(.4)
        xdo("keyup", name)
        time.sleep(after)

    def latest():
        return max(((int(p.name[6:]), p) for p in home.glob("**/*.living/world-*")
                    if p.name[6:].isdigit()), default=(0, None))

    def save(stage):
        number, _ = latest()
        key("k")
        wait(lambda: latest()[0] > number, f"Waiting for K at {stage}")
        copy = out / f"{stage}.world"
        shutil.copyfile(latest()[1], copy)
        record = snapshot(copy)
        body, = json.loads(record["participant"]["payload"])["assemblies"]
        cells = record["state"]["materials"]["field"]["cells"]
        water = [c["water"] for c in cells]
        assert sum(water) == 10000 and water[2] >= 500 and water[3] > 0
        assert water[5] == (3200 if stage in ("loaded", "landed") else 0)
        receipt = body["tank"]["receipt"]
        assert body["authority"] == "dynamic"
        assert (receipt["stored"] if receipt else 0) == water[5]
        print(stage, record["state"]["tick"], water, flush=True)
        capture(out, bus, stage)
        return body

    see("Play")
    key("F5")
    see("Stop")
    time.sleep(6)
    if not reopen:
        assert latest()[0] == 0
        capture(out, bus, "initial")
        key("v")
        key("e", 4)
        save("cold")
    else:
        assert latest()[1].read_bytes() == (out / "cold.world").read_bytes()
        key("b")
        save("recovered")
        key("h", 2.5)
        key("b")
        loaded = save("loaded")
        time.sleep(4)
        landed = save("landed")
        assert abs(landed["rotation"][0]) > .1
        assert loaded["tank"]["receipt"] == landed["tank"]["receipt"]
        replay(out)
    key("Escape")
    key("shift+F5")
    see("Play")
    if not reopen:
        return (home / "Material Lock",)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("editor", type=Path)
    parser.add_argument("--project", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--private", type=int, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Disabled assertions: run without -O")
    out = args.out.resolve()
    if args.private:
        assert Path.cwd() == Path.home() and os.environ.get("BLOCKLOOM_TEST_PLAY")
        source = Path((out / "project.txt").read_text())
        project = Path.home() / "Material Lock"
        shutil.copytree(source, project)
        session(args.private, args.editor, out, False, 1, exercise, ["--project", project])
    else:
        if not args.project:
            parser.error("No sample: use --project with a fresh linked Material Lock project")
        binaries = [args.editor, args.project / ".blockloom/runtime/bin/blockloom-runtime"]
        before = [digest(p) for p in binaries]
        out.mkdir()
        (out / "project.txt").write_text(str(args.project.resolve()))
        os.environ["BLOCKLOOM_TEST_PLAY"] = "1"
        launch(args.editor.resolve(), out, False, 1, __file__)
        assert before == [digest(p) for p in binaries]

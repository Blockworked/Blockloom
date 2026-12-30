#!/usr/bin/env python3
"""Create, preview, change and reopen a native material field on private X11."""

import argparse
import json
import os
from pathlib import Path
import tempfile
import time
import zlib

import dbus
from layout_evidence import digest
from room_layout import PROPS, accessible, capture, launch, session, xdo


def water_at(tick):
    left, right, bank = 10000, 0, 0
    # For these two passive faces the normalized fill differences simplify.
    for _ in range(tick):
        into_right = min(120, (left - right) // 8)
        into_bank = min(120, (right - 4 * bank) // 32)
        assert min(into_right, into_bank) >= 0
        left -= into_right
        right += into_right - into_bank
        bank += into_bank
    return left, right, bank


def check_live(tree):
    names = {node["name"] for node in json.loads(tree.read_text())}
    prefix = "Finite materials at tick "
    tick, = [int(name[len(prefix):]) for name in names if name.startswith(prefix)]
    left, right, bank = water_at(tick)
    expected = {
        "Owner yard / schema 1 / topology 1",
        "Water 10000 tokens in 3 stores",
        f"Heat {50 * tick} tokens, {50 * tick} added, 0 removed",
        f"@left {left}/10000 water, 0 heat",
        f"@right {right}/10000 water, 0 heat",
        f"@bank {bank}/2500 water, {50 * tick} heat, wet, hot, failed, first wet at 28",
        "yard / valve 1", "yard / dig 1", "yard / return 0", "yard / heat 1",
    }
    assert expected <= names, expected - names
    return tick


def read_world(expected, earliest):
    root = Path(os.environ["BLOCKLOOM_DATA_DIR"])
    files = [p for p in root.glob("**/*.living/world-*") if p.name[6:].isdigit()]
    if not files:
        return
    newest = max(files, key=lambda p: int(p.name.split("-")[-1]))
    try:
        data = newest.read_bytes()
    except FileNotFoundError:
        return  # The keeper rotated the file during the read.
    header, packed = data.split(b"\n", 1)
    assert header.startswith(b"blockloom living world 1 ")
    assert zlib.crc32(packed) == int(header.split()[-1], 16)
    world = json.loads(zlib.decompress(packed))
    assert world["spec"] == expected
    field = world["state"]["materials"]["field"]
    tick = field["tick"]
    if tick < earliest:
        return
    assert tick == world["state"]["tick"]
    left, right, bank = water_at(tick)
    cells = field["cells"]
    assert [c["water"] for c in cells] == [left, right, bank]
    assert left + right + bank == 10000
    assert cells[2]["first_wet"] == 28
    assert [c["heat"] for c in cells] == [0, 0, tick * 50]
    assert field["supplied"] == tick * 50 and field["removed"] == 0
    assert field["topology"] == 1
    return field, data


def exercise(app, bus, out, _player, _scale, reopen):
    def wait(test, why, seconds=15):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            assert app.poll() is None, "Editor closed"
            result = test()
            if result:
                return result
            time.sleep(.15)
        raise TimeoutError(why)

    window = wait(lambda: xdo("search", "--onlyvisible", "--pid", app.pid, check=False),
                  "Waiting for Blockloom", 60).splitlines()[0]
    xdo("windowfocus", "--sync", window)
    status = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    status.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(True), dbus_interface=PROPS)

    def key(*keys):
        assert xdo("getwindowfocus") == window
        xdo("key", "--delay", "80", *keys)
        time.sleep(.18)

    def see(text, seconds=15):
        wait(lambda: any(text in n["name"] for n in accessible(bus)), text, seconds)

    def bounds(name):
        def read():
            return next((n.get("bounds") for n in accessible(bus, name)
                         if n["name"] == name and "bounds" in n), None)
        x, y, w, h = wait(read, name)
        assert w > 0 and h > 0, (name, x, y, w, h)
        return x, y, w, h

    def click(name):
        x, y, w, h = bounds(name)
        xdo("mousemove", "--window", window, x + w // 2, y + h // 2)
        xdo("click", 1)
        time.sleep(.25)

    project = Path.home() / "projects" / "Spillway"
    index = project / "project.blockloom"

    def saved():
        return json.loads(index.read_text()).get("living")

    def play(expected, previous):
        key("F5")

        def reported():
            prefix = "Finite materials at tick "
            line = next((n["name"] for n in accessible(bus)
                         if n["name"].startswith(prefix)), None)
            return int(line[len(prefix):]) if line else None
        first = wait(reported, "Live material report", 90)
        assert first >= previous, (first, previous)
        see("10000 tokens in 3 stores")
        see("wet, hot, failed, first wet at 28", 90)
        click("Pause")
        see("Resume")
        name = "06-resume" if previous else "04-play"
        capture(out, bus, name)
        paused = check_live(out / (name + ".json"))
        assert paused >= max(first, 28)
        click("Stop")
        wait(lambda: any(n["name"] == "Play" for n in accessible(bus)), "Stop Play")
        field, data = wait(lambda: read_world(expected, paused), "Save living inventory", 45)
        (out / (name + ".world")).write_bytes(data)
        record = dict(first=first, paused=paused, inventory=field)
        (out / (name + "-inventory.json")).write_text(json.dumps(record, indent=2) + "\n")
        assert saved() == expected
        print(f"{name} first tick {first}, paused report {paused}, saved {field['tick']}", flush=True)
        return field["tick"]

    see("All projects")
    if not any(n["name"] == "Set up" for n in accessible(bus)):
        key("ctrl+k")
        see("Command palette")
        key("l", "i", "v", "i", "n", "g", "space", "w", "o", "r", "l", "d", "Return")
    see("Set up")
    # Pull up the dock by its divider above the panel title.
    top = bounds("Set up")[1]
    if top > 360:
        xdo("mousemove", "--window", window, 500, top - 37)
        time.sleep(.12)
        xdo("mousedown", 1)
        for y in range(top - 47, 150, -25):
            xdo("mousemove", "--window", window, 500, y)
            time.sleep(.06)
        xdo("mouseup", 1)
        wait(lambda: bounds("Set up")[1] <= 360, "Expand the panel")
    click("Finite materials")
    if reopen:
        assert saved() == reopen[1]
        see("Preview 60 ticks")
        click("Preview 60 ticks")
        see("1080 of 2500 water, 3000 heat, wet, hot, failed, first wet at tick 28")
        capture(out, bus, "05-reopen")
        if reopen[2]:
            resumed = play(reopen[1], reopen[2])
            click("bank")
            click("Water capacity")
            key("ctrl+a", "2", "4", "0", "0", "Return")
            click("Apply")
            wait(lambda: saved()["materials"]["cells"][2]["capacity"] == 2400,
                 "Author an incompatible storage shape")
            before = read_world(reopen[1], resumed)
            assert before is not None
            key("F5")
            see("material field or clock changed", 90)
            capture(out, bus, "07-stale")
            click("Stop")
            wait(lambda: any(n["name"] == "Play" for n in accessible(bus)), "Stop Play")
            assert read_world(reopen[1], resumed) == before, "Stale recipe wrote a new world"
            click("Finite materials")
            key("ctrl+z")
            wait(lambda: saved() == reopen[1], "Restore the saved recipe")
        return

    assert saved() is None
    click("Start with one cell")
    click("Preview 60 ticks")
    see("0 of 1000 water, 0 heat")
    click("Add terrain support")
    see("Invalid terrain support")
    see("Terrain actor")
    capture(out, bus, "00-terrain")
    click("Drop changes")
    assert saved() is None
    click("Add two vessels and a bank")
    click("Turn on")
    click("Preview 60 ticks")
    see("883 of 2000 water, 0 heat, wet, failed, first wet at tick 32")
    capture(out, bus, "01-preview")
    assert saved() is None, "Preview wrote the world"
    click("Copy field")
    click("Remove field")
    click("Paste field")
    click("bank")
    click("Water capacity")
    key("ctrl+a", "1", "Return")
    see("Invalid storage in bank")
    capture(out, bus, "02-invalid")
    click("Apply")
    assert saved() is None, "Refused edit wrote the world"
    click("Water capacity")
    key("ctrl+a", "2", "5", "0", "0", "Return")
    click("Finite materials")
    click("Edit controls")
    click("Fields")
    key("ctrl+a")
    xdo("type", "--delay", 40, "dig 1, heat 1, return 0, valve 1")
    key("Return")
    click("Clock and limits")
    click("Tick, in ms of play")
    key("ctrl+a", "1", "0", "0", "Return")
    click("Finite materials")
    click("Preview 60 ticks")
    see("1080 of 2500 water, 3000 heat, wet, hot, failed, first wet at tick 28")
    click("Apply")
    key("ctrl+s")
    expected = wait(saved, "Save field")
    assert expected["enabled"] and expected["materials"]["cells"][2]["capacity"] == 2500
    assert expected["regions"][0]["fields"] == {"valve": 1, "dig": 1, "heat": 1, "return": 0}
    assert expected["clock"]["tick_millis"] == 100
    capture(out, bus, "03-accepted")
    key("ctrl+z", "ctrl+s")
    wait(lambda: saved() is None, "Undo field and controls together")
    key("ctrl+y", "ctrl+s")
    wait(lambda: saved() == expected, "Redo field and controls")
    capture(out, bus, "04-redo")
    previous = play(expected, 0) if os.environ.get("BLOCKLOOM_TEST_PLAY") else 0
    click("All projects")
    see("Room layout")
    return project, expected, previous


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Checks disabled: run Python without optimization")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--private", type=int, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.private:
        session(args.private, args.executable, args.out, False, 1, exercise,
                ["--new-project", "Spillway", "--mode", "3d", "--location", Path.home() / "projects"])
    else:
        if args.out:
            args.out.mkdir(mode=0o700)
        out = args.out or Path(tempfile.mkdtemp(prefix="finite-materials-"))
        editor = args.executable.resolve(strict=True)
        binaries = [editor]
        if os.environ.get("BLOCKLOOM_TEST_PLAY"):
            binaries.append(editor.with_name("blockloom-runtime"))
        before = {p.name: digest(p) for p in binaries}
        launch(editor, out.resolve(), False, 1, __file__)
        assert before == {p.name: digest(p) for p in binaries}, "A binary changed during the test"
        assets = {p.name: digest(p) for p in sorted(out.glob("[0-9]*"))}
        (out / "run.json").write_text(json.dumps(dict(binaries=before, files=assets), indent=2) + "\n")

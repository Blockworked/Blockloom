#!/usr/bin/env python3
"""Test an exported Bellroot across process and scene boundaries on a private display."""
import argparse
import json
import os
from pathlib import Path
import subprocess as sp
import time

from creature_evidence import binary, frame
from room_layout import launch, session, stop, xdo


def play(first, bus, out, player, scale, reopen):
    app = first
    saves = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/saves"
    game = json.loads((exe.parent / "game/game.pack").read_bytes())["project"]
    actors = game["scenes"][0]["actors"]

    def find(name):
        matches = [a["id"] for a in actors if a["name"] == name]
        assert len(matches) == 1, (name, matches)
        return matches[0]

    ids = {name: find(name) for name in ["Pollen lift", "Holdfast", "Sun seed", "Receiver"]}
    runs = []

    def shot(name, status):
        assert app.poll() is None
        return frame(out, name, status)

    def focus():
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            windows = xdo("search", "--onlyvisible", "--pid", app.pid, check=False)
            if windows:
                xdo("windowfocus", "--sync", windows.splitlines()[0])
                break
            if app.poll() is not None:
                raise RuntimeError("Exported game exited")
            time.sleep(.2)
        else:
            raise TimeoutError("No window")
        path = Path(f"/proc/{app.pid}/exe").readlink()
        print(path, flush=True)
        assert path.is_relative_to(exe.parent)
        runs.append(binary(path))
        time.sleep(3.)

    def key(k, t=.12):
        xdo("keydown", k)
        time.sleep(t)
        xdo("keyup", k)
        time.sleep(.4)

    def save(label, deliveries):
        files = list(saves.glob("*.json"))
        assert len(files) == 1, files
        data = json.loads(files[0].read_bytes())
        (out / f"{label}.json").write_text(json.dumps(data, indent=2))
        values = {k: v["value"] for k, v in data["globals"].items()}
        print(label, values, flush=True)
        assert values["Checkpoint"] == 1 + deliveries
        assert values["Transfer count"] == deliveries
        assert values["Last holder"] == ids["Receiver" if deliveries else "Pollen lift"]
        return data

    def boot(index):
        with (out / f"boot{index}.log").open("w") as log:
            return sp.Popen([exe], stdout=log, stderr=sp.STDOUT)

    assert not list(saves.glob("*.json"))
    instructions = json.dumps(game["scenes"][0])
    tap = "Tap F to catch the seed" in instructions
    store = "hold S to store it" in instructions
    direction = "s" if store else "w"
    held_text = "Seed held"
    done_text = "One seed stored" if store else "One seed delivered"
    focus()
    waiting = shot("01-wait", "catch the seed")
    key("m")
    moved = shot("02-moved", "catch the seed")
    if tap:
        key("f")
        time.sleep(2.9)
    else:
        key("space", 3.)
    held_y = shot("03-held", held_text)
    assert 5 <= waiting - moved <= 9 and 14 <= moved - held_y <= 19
    held = save("held", 0)
    stop(app)
    for i, status in [(2, held_text), (3, done_text)]:
        app = boot(i)
        try:
            focus()
            start = shot(f"boot{i}", status)
            if i == 2:
                assert start == held_y
            key("u")
            assert shot(f"away{i}", "Outside the nursery") is None
            key("r")
            time.sleep(.6)
            assert shot(f"return{i}", status) == start
            key(direction, 3.)
            shot(f"receiver{i}", done_text)
            if i == 2:
                delivered = save("delivered", 1)
                assert held != delivered
            else:
                assert save("again", 1) == delivered
        finally:
            stop(app)

    # Only the private test profile is changed. Simulate an old slot and a stale owner.
    file, = saves.glob("*.json")
    for i in [4, 5]:
        old = json.loads(json.dumps(held))
        if i == 4:
            del old["globals"]["Last holder"], old["globals"]["Transfer count"]
        else:
            old["globals"]["Last holder"]["value"] = "retired_grip"
        file.write_text(json.dumps(old))
        app = boot(i)
        try:
            focus()
            if i == 4:
                assert shot("legacy", held_text) == held_y
                key(direction, 3.)
                shot("migrated", done_text)
                assert save("migrated", 1) == delivered
            else:
                key(direction, .5)
                shot("stale", "Saved owner changed")
                assert json.loads(file.read_bytes()) == old
        finally:
            stop(app)
    (out / "binaries.json").write_text(json.dumps({"launch": str(exe), "runs": runs,
                                                   "ids": ids}, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--private", type=int)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    exe = args.binary.resolve()
    if args.private:
        os.environ["GIO_USE_VFS"] = "local"
        session(args.private, exe, out, False, 1, play)
    else:
        launch(exe, out, False, 1, __file__)

#!/usr/bin/env python3
"""Create, pin and cold-open an isolated marked part through Studio in a disposable X11 session."""
import argparse
import json
import os
from pathlib import Path
import shutil
import time

from creature_evidence import frame, movie, running, studio
from room_layout import accessible, capture, launch, session, xdo


def exercise(app, bus, out, player, scale, reopen):
    window, wait, see, click, edit = studio(app, bus)
    if reopen:
        see("All projects")
        with movie(out / "play.mp4", window):
            xdo("key", "F5")
            see("Stop")
            time.sleep(3)
            running(app, out, exe)
            capture(out, bus, "visible")
            xdo("key", "shift+F5")
        return

    see("Creature kit")
    with movie(out / "create.mp4", window):
        click("Creature kit")
        see("Add anchor")
        edit("Family name", "Marsh shoe")
        click("Support")
        capture(out, bus, "template")
        click("Shape this part")
        see("New detail")
        click("Lock size")
        click("Marking")
        click("Add marking")
        click("Lock marking")
        capture(out, bus, "marking")
        edit("Seed", "25")
        click("New detail")
        click("Keep")
        click("Review project")
        see("Accept and save")
        click("Copy look reference")
        see("Reference copied")
        import gi
        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk, Gdk
        copied = json.loads(Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).wait_for_text())
        capture(out, bus, "reference")
        click("Accept and save")
        see("All projects")
        time.sleep(1)
    home = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects/Marsh shoe"
    kit = json.loads((home / "looks.json").read_bytes())
    assert copied["kit"] == kit
    assert copied["part"] == {"function": "Support", "family": kit["family"], "path": "part/1"}
    index = json.loads((home / "assets/creatures/editions" / (kit["digest"] + ".json")).read_bytes())
    assert index["slots"]["part/1"]["mm"] == [[-70]*3, [70]*3]
    body = json.loads((home / "surfaces.json").read_bytes())["parts"]["part/1"]
    assert body["seed"] == 25 and body["protect_size"] and body["stencil"]["locked"]
    (out / "copied.json").write_text(json.dumps(copied, indent=2))
    shutil.copytree(home, out / "created")
    return home, None


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--private", type=int)
    args = parser.parse_args()
    destination = args.out.resolve()
    destination.mkdir(parents=True, exist_ok=True)
    exe = args.binary.resolve()
    if args.private:
        session(args.private, exe, destination, False, 1, exercise)
    else:
        os.environ["BLOCKLOOM_TEST_PLAY"] = "1"
        launch(exe, destination, False, 1, __file__)

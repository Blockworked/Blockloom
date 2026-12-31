#!/usr/bin/env python3
"""Edit an accepted surface, review, publish, reopen cold and play the copy."""
import argparse
import json
import os
from pathlib import Path
import time

from creature_evidence import frame, movie, running, snapshot, studio
from room_layout import capture, launch, session, xdo


def exercise(app, bus, out, player, scale, reopen):
    window, wait, see, click, edit = studio(app, bus)
    see("All projects")
    pilot = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects"
    if reopen:
        capture(out, bus, "reopened")
        with movie(out / "play.mp4", window):
            xdo("key", "F5")
            see("Stop")
            time.sleep(2)
            running(app, out, exe)
            capture(out, bus, "play")
            if graph:
                xdo("keydown", "space")
                time.sleep(3)
                xdo("keyup", "space")
                frame(out, "painted-grip", "Seed held", True)
                xdo("keydown", "w")
                time.sleep(3)
                xdo("keyup", "w")
                frame(out, "painted-lift", "One seed delivered", True)
            else:
                time.sleep(5)
            running(app, out, exe)
            xdo("key", "shift+F5")
        return
    before = (source / "surfaces.json").read_bytes() if not graph else None
    original = json.loads(before) if before else None
    with movie(out / "edit.mp4", window):
        xdo("key", "--clearmodifiers", "ctrl+k")
        see("Command palette")
        xdo("type", "--delay", 45, "Creature surfaces")
        xdo("key", "Return")
        if graph:
            see("Add surface")
            for name, brush in [("Holdfast", "Scale"), ("Stalk", "Fold"),
                                ("West frond","Vane"), ("East frond","Vane"),
                                ("West bell","Speckle"), ("East bell","Speckle"),
                                ("Pollen lift","Keratin")]:
                click(f"Edit {name}")
                click("Add surface")
                click("Material")
                click(brush)
                if name=="Pollen lift":
                    click("Marking")
                    click("Add marking")
                    click("Lock marking")
                    click("Mask")
                    capture(out, bus, "protected")
                    click("Colour")
            edit("Seed","25")
            click("New detail")
            click("Keep")
        else:
            see("New detail")
            time.sleep(.5)
            capture(out, bus, "start")
            click("Marking")
            click("Unlock marking")
            click("Lock marking")
            click("Mask")
            capture(out, bus, "lock")
            click("Shape")
            click("Silhouette")
            click("Increase Span")
            click("Next")
            capture(out, bus, "span")
            click("Layer bends")
            click("Lock bend")
            capture(out, bus, "bend")
            click("Colour")
            click("Material")
            click("Increase Texture scale")
            click("Undo")
            edit("Seed", "25")
            click("New detail")
            click("Before")
            capture(out, bus, "before")
            click("Proposed")
            capture(out, bus, "after")
            click("Reject")
            click("New detail")
            click("Keep")
            click("Undo")
            click("Redo")
        click("Review project")
        see("Accept and save")
        capture(out, bus, "review")
        click("Accept and save")
        new = wait(lambda: next((d for d in pilot.iterdir()
                                  if d != source and (d / "surfaces.json").is_file()), None),
                   "Save a surface copy")
        time.sleep(1)
    updated = json.loads((new / "surfaces.json").read_bytes())
    if graph:
        assert not (source / "surfaces.json").exists()
        assert len(updated["parts"])==7
        grip=updated["parts"]["part/6"]
        assert grip["stencil"]["locked"] and grip["seed"]==25
        assert grip["materials"][0]["grain"]=="Keratin"
    else:
        assert before == (source / "surfaces.json").read_bytes()
        protected, = [k for k, v in original["parts"].items()
                      if v.get("stencil") and v["stencil"]["locked"]]
        a, b = [v["parts"][protected] for v in [original, updated]]
        assert a["stencil"]["locked"] and a["stencil"] == b["stencil"]
        assert a["span"] + 5 == b["span"] and a["seed"] != b["seed"] == 25
        a.update(seed=25, span=b["span"])
        changed = 0
        for i, (x, y) in enumerate(zip(a["layers"], b["layers"])):
            if not x.get("bend"):
                continue
            left, right = x["bend"], y["bend"]
            assert abs(right["offset"]) <= left["limit"]
            if i == 1:
                left["locked"] = True
            else:
                changed += int(left["offset"] != right["offset"])
                left["offset"] = right["offset"]
        assert changed >= 2 and original == updated
    for file in ("recipe.json", "rig.json"):
        assert json.loads((new / file).read_text()) == json.loads((source / file).read_text())
    assert set(file.name for file in (new / "assets/creatures").iterdir()) - set(
        file.name for file in (source / "assets/creatures").glob("*"))
    snapshot(new, out / "copy")
    return new, None


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--private", type=int)
    parser.add_argument("--project", type=Path)
    args = parser.parse_args()
    destination = args.out.resolve()
    destination.mkdir(parents=True, exist_ok=True)
    exe = args.binary.resolve()
    src = destination / "source"
    if args.private:
        os.environ["GIO_USE_VFS"] = "local"
        graph = not (src/"surfaces.json").exists()
        source = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects/Original"
        snapshot(src, source)
        session(args.private, exe, destination, False, 1, exercise, ["--project", source])
    else:
        snapshot(args.project.resolve(strict=True), src)
        os.environ["BLOCKLOOM_TEST_PLAY"] = "1"
        launch(exe, destination, False, 1, __file__)

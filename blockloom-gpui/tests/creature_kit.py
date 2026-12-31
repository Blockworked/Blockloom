#!/usr/bin/env python3
"""Construct and play a family through Studio in a disposable X11 session."""
import argparse
import json
import os
from pathlib import Path
import shutil
import time

from creature_evidence import frame, movie, running, studio
from room_layout import accessible, capture, launch, session, xdo


def exercise(app, bus, out, player, scale, reopen):
    window, wait, see, click, edit = studio(app,bus)

    def propose():
        for _ in range(8):
            click("Regenerate selection")
            names = [n["name"] for n in accessible(bus)]
            if "Reject" in names:
                return
            click("Next seed")
        raise AssertionError("No alternative")

    def review():
        click("Review project")
        see("Accept and save")
        capture(out, bus, "new-review" if reopen else "review")
        click("Accept and save")
        see("All projects")

    if reopen:
        see("All projects")
        xdo("key", "--clearmodifiers", "ctrl+k")
        see("Command palette")
        xdo("type", "--delay", 55, "Creature kit")
        xdo("key", "Return")
        see("#3  West frond")
        capture(out, bus, "reopened")
        with movie(out / "revise.mp4", window):
            click("Variation")
            click("#3  West frond")
            edit("Seed", "25")
            for _ in range(24):
                propose()
                click("Original")
                click("Proposal")
                click("Use variant")
                if not any(n["name"] == "Reject" for n in accessible(bus)):
                    break
                click("Reject")
                click("Next seed")
            else:
                raise AssertionError("No usable alternative")
            click("Undo")
            capture(out, bus, "after-undo")
            click("Redo")
            capture(out, bus, "after-redo")
            review()
            original = reopen[0]
            new = wait(lambda: next((d for d in original.parent.iterdir()
                                     if d != original and (d / "recipe.json").is_file()), None),
                       "Publish another project")
            assert (original / "recipe.json").read_bytes() == (out / "created/recipe.json").read_bytes()
            before, after = [json.loads((d / "recipe.json").read_bytes()) for d in (original, new)]
            assert before["key"] == after["key"]
            changed = [b for a, b in zip(before["parts"], after["parts"]) if a != b]
            assert len(changed) == 1 and changed[0]["id"] == 3
            assert changed[0]["lock_mark"] and changed[0]["pattern"] == "Chevron"
            assert changed[0]["ink"] == "Rose"
            shutil.copytree(new, out / "variant")
        return
    see("Creature kit")
    with movie(out / "create-play.mp4", window):
        capture(out, bus, "projects")
        click("Creature kit")
        see("Add anchor")
        capture(out, bus, "blank")
        edit("Family name", "Bellroot")
        click("Add anchor")
        edit("Part name", "Holdfast")
        click("Above")
        edit("Part name", "Stalk")
        click("Mark and ink")
        click("Left")
        edit("Part name", "West frond")
        click("Decrease Travel")
        click("Mark and ink")
        click("Mirror")
        edit("Part name", "East frond")
        capture(out, bus, "mirror")
        click("#2  Stalk")
        click("Eye")
        edit("Part name", "Iris")
        click("#2  Stalk")
        click("Grip")
        edit("Part name", "Pollen lift")
        click("Twin")
        click("Mark and ink")
        for label, name in [("#3  West frond", "West bell"), ("#4  East frond", "East bell")]:
            click(label)
            click("Above")
            edit("Part name", name)
        click("Far")
        capture(out, bus, "far")
        click("Far")
        click("Interaction")
        click("Lift")
        capture(out, bus, "lift")
        for _ in range(6):
            click("Decrease Opening")
        see("strikes")
        click("Variation")
        click("#3  West frond")
        edit("Seed", "25")
        propose()
        capture(out, bus, "rejected")
        click("Try up to 8 more")
        see("No fit in the next 8 seeds")
        capture(out, bus, "no-fit")
        click("Reject")
        for _ in range(6):
            click("Undo")
        click("Parts")
        review()
        home = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects/Bellroot"
        wait(lambda: (home / "recipe.json").is_file(), "Create project")
        see("All projects")
        capture(out, bus, "created")
        xdo("key", "F5")
        see("Stop")
        time.sleep(3)
        def shot(name, expected):
            running(app,out,exe)
            return frame(out, name, expected, True)

        def hold(key,seconds):
            xdo("keydown", key)
            time.sleep(seconds)
            xdo("keyup", key)
            time.sleep(.3)
        running(app,out,exe)

        ready = shot("live", "catch the seed")
        hold("m",.1)
        moved = shot("moved", "catch the seed")
        assert ready - moved in range(5, 10)
        hold("space", 3)
        held = shot("held", "Seed held")
        assert moved - held in range(14, 19)
        hold("b",.1)
        hold("w",.6)
        assert shot("blocked", "Route blocked") == held
        hold("b",.1)
        hold("d",.1)
        hold("w",.6)
        assert shot("support", "Support lost") == held
        hold("d",.1)
        hold("w",3)
        shot("delivered", "One seed delivered")
    xdo("key", "shift+F5")
    wait(lambda:any(v["name"]=="Play" for v in accessible(bus)), "Stop Play")
    click("All projects")
    see("Room layout")
    shutil.copytree(home, out / "created")
    return (home, None)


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
        os.environ["GIO_USE_VFS"] = "local"
        session(args.private, exe, destination, False, 1, exercise)
    else:
        os.environ["BLOCKLOOM_TEST_PLAY"] = "1"
        launch(exe, destination, False, 1, __file__)

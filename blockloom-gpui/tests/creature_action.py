#!/usr/bin/env python3
"""Change a painted Lift project into Store in Studio and try both calls and directions."""
import argparse
import json
import os
from pathlib import Path
import time

from creature_evidence import frame, movie, running, snapshot, studio
from room_layout import capture, launch, session, xdo


def test(app, bus, out, player, scale, reopen):
    window, wait, see, click, _ = studio(app, bus)
    see("All projects")
    if not reopen:
        with movie(out / "edit.mp4", window):
            xdo("key", "--clearmodifiers", "ctrl+k")
            see("Command palette")
            xdo("type", "--delay", 35, "Creature kit")
            xdo("key", "Return")
            see("#3  West frond")
            click("Interaction")
            click("Store")
            click("Tap F")
            capture(out, bus, "action")
            click("Review project")
            see("Accept and save")
            click("Accept and save")
            dest = wait(lambda: next((p for p in source.parent.iterdir()
                        if p != source and (p/"recipe.json").is_file()), None), "Save Store")
            time.sleep(1)
        original = json.loads((source / "recipe.json").read_bytes())
        assert (original["action"], original["call"]) == ("Lift", "Hold")
        original.update(action="Store", call="Tap")
        assert original == json.loads((dest/"recipe.json").read_bytes())
        for name in ["surfaces.json", "looks.json"]:
            assert (source / name).read_bytes() == (dest / name).read_bytes()
        snapshot(dest, out / "copy")
        return dest, None
    with movie(out / "play.mp4", window):
        xdo("key", "F5")
        see("Stop")
        time.sleep(3.)
        running(app, out, exe)

        def hold(k, t=1.):
            xdo("keydown", k)
            time.sleep(t)
            xdo("keyup", k)
            time.sleep(.4)

        before = frame(out, "ready", "catch the seed", True)
        hold("space", 1.6)
        assert frame(out, "ignore-space", "catch the seed", True) == before
        hold("f", .12)
        time.sleep(2.4)
        grip = frame(out, "caught", "Seed held", True)
        assert before > grip
        hold("w", 1.3)
        assert frame(out, "ignore-w", "Seed held", True) == grip
        hold("b", .12)
        hold("s")
        assert frame(out, "blocked", "Nest missing", True) == grip
        hold("b", .12)
        hold("s", 2.5)
        frame(out, "delivered", "One seed stored", True)
        running(app, out, exe)
        xdo("key", "shift+F5")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--project", type=Path)
    p.add_argument("--private", type=int)
    args = p.parse_args()
    exe = args.binary.resolve()
    out = args.out.resolve()
    if args.private:
        os.environ["GIO_USE_VFS"] = "local"
        source = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects/Original"
        snapshot(out / "source", source)
        session(args.private, exe, out, False, 1, test, ["--project", source])
    elif args.project is None:
        p.error("Missing project: choose a saved Lift project with --project")
    else:
        out.mkdir(exist_ok=False, parents=True)
        snapshot(args.project, out / "source")
        os.environ["BLOCKLOOM_TEST_PLAY"] = "1"
        launch(exe, out, False, 1, __file__)

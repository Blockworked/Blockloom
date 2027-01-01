#!/usr/bin/env python3
"""Matches a prop to a clip somebody else's renderer and solver made, and
holds it against clips of other releases it never saw.

    python3 scripts/motion_clip_match.py CLIPS [from-40 from-58 from-22] [--json OUT]

CLIPS has releases as scripts/motion_clip.py films them, as .mp4 files or
folders of pictures, named by the degrees they are let go from. The first that
is named is matched, and the others are only held against what came out. What goes in is what somebody could
measure on the thing and click in the footage, which is written down below.
The .truth.csv beside each clip is read at the very end, to say how far off
the following was, and decides nothing.

It needs target/debug/blockloom-shell (or BLOCKLOOM_SHELL) and a runtime
beside it.
"""

import argparse
import csv
import importlib.util
import json
import math
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("yard", ROOT / "res/samples/motion-yard/make.py")
yard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(yard)

# Measured with a tape and a scale: metres and kilograms.
BOLT, ARM, MASS = 1.7, 0.6, 1.8
BOX = [0.26, 0.3, 0.26]
POST = {"size": [0.12, 1.08, 0.3], "middle": -0.2973}
# The window is so far beside and above the middle of the box.
WINDOW = (0.02, 0.02)
# Clicked in the footage: the bolt, the window in the first picture of each
# clip, and the last picture it is still held in.
PIVOT = [310.5, 131.5]
CLICKED = {"from-40": [386.5, 216.0]}
HELD = 8


def actor(sh, name, size, at):
    own = sh("add-actor", shape="Cuboid", name=name)
    sh("set-actor-placement", actorId=own, placement={"position": at, "rotation": [0, 0, 0], "scale": 1.0})
    sh("set-actor-visual", actorId=own, visual={"shape": "Cuboid", "color": "#8a3324", "size": size})
    # Two surfaces make one bounce between them. By the livelier, so that the
    # post doesn't have to be changed as well.
    sh("add-collider", actorId=own, collider={
        "geometry": {"kind": "FromLook"}, "material_overrides": {"bounce_combine": "Maximum"}})
    return own


def scene(sh):
    sh("sync-status")
    for old in sh.state["project"]["actors"]:
        sh("remove-actor", actorId=old["id"])
    actor(sh, "Post", POST["size"], [POST["middle"], POST["size"][1] / 2, 0])
    own = actor(sh, "Feeder", BOX, [0, BOLT - ARM, 0])
    sh("set-rigidbody", actorId=own, rigidbody={"mass": {"mode": "Explicit", "mass": MASS}})
    sh("add-constraint", actorId=own, constraint={"kind": "Hinge", "axis": [0, 0, 1], "anchor": [0, ARM, 0]})
    return own


def spot(name):
    """Where the window is in the first picture, as clicked."""
    if name in CLICKED:
        return CLICKED[name]
    turn = math.radians(float(name.split("-")[1]))
    far = math.hypot(CLICKED["from-40"][0] - PIVOT[0], CLICKED["from-40"][1] - PIVOT[1])
    turn += math.atan2(WINDOW[0], ARM - WINDOW[1])
    return [round(PIVOT[0] + far * math.sin(turn)), round(PIVOT[1] + far * math.cos(turn))]


def follow(sh, motion, source, name, role):
    clip = sh("add-motion-clip", motion=motion, source=str(source))["clip"]
    clips = sh("read-motion", motion=motion)["document"]["clips"]
    film = next(c for c in clips if c["id"] == clip)["film"]
    film.update({
        "pivot": PIVOT, "from": HELD - 1, "held": True,
        "hangs": -math.degrees(math.atan2(WINDOW[0], ARM - WINDOW[1])),
        "mark": {"fixes": [[HELD - 1, spot(name)]], "half": 20},
    })
    if not film["rate"]:
        film["real"] = 30.0
    sh("edit-motion", motion=motion, change={"clips": clips})
    done = sh("follow-motion-clip", motion=motion, clip=clip, role=role)
    yard.check(done["trial"], f"{name} can't be followed: {done.get('trouble')}")
    for sign in done["signs"]:
        print(f"  {name}: {sign['says']}")
    return clip, done["trial"]


def off(sh, motion, clip, truth, arm):
    """How far what was followed is off from what the other program had."""
    told = sh("read-motion", motion=motion)["clips"][clip]["seen"]
    real = {int(r["picture"]): float(r["turn"]) for r in csv.DictReader(truth.open())}
    all = []
    for place in told["places"]:
        x, y = place["at"][0] - PIVOT[0], place["at"][1] - PIVOT[1]
        all.append(math.degrees(math.atan2(x, y)) - arm - real[place["picture"]])
    return {"most": max(map(abs, all)), "usual": math.sqrt(sum(a * a for a in all) / len(all)), "pictures": len(all)}


def show(name, one):
    beat = one.get("beat") or {}
    print(f"  {name}: off by {one['worst']:.2f} at most and {one['usual']:.2f} usually, {one['landings']}")
    for key in ("late", "latest", "period", "left", "hits", "back"):
        if key in beat:
            print(f"    {key}: {beat[key]}")


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("clips", type=Path)
    args.add_argument("names", nargs="*", default=["from-40", "from-58", "from-22"])
    args.add_argument("--json", type=Path)
    args.add_argument("--near", type=float, help="degrees that still pass, in place of the usual")
    args = args.parse_args()
    source = lambda name: next(p for p in (args.clips / f"{name}.mp4", args.clips / name / "0001.png") if p.exists())
    learn, *kept = args.names
    out = {}
    with tempfile.TemporaryDirectory(prefix="motion-clip-") as temp:
        sh = yard.Editor(Path(temp))
        try:
            sh("create-project", name="Feeder", location=temp, mode="ThreeD")
            own = scene(sh)
            motion = sh("create-motion", name="Feeder and post", actor=own, follows="Turn")["motion"]
            if args.near:
                sh("edit-motion", motion=motion, change={"near": args.near})
            clips = {learn: follow(sh, motion, source(learn), learn, "Learn")}
            # A clip takes back what was said of whose the example is.
            sh("edit-motion", motion=motion, change={"leave": {
                "basis": "Synthetic", "note": "Filmed in Blender by scripts/motion_clip.py", "share": True}})
            found = sh("match-motion", motion=motion)
            print(f"{found['standing']}, {found['plays']} plays, {found['took']} s")
            for one in found["candidates"]:
                print(f"{one['name']}: {one['recipe']}")
                show(learn, one["learn"][0])
            out["match"] = {k: found[k] for k in ("standing", "plays", "took", "known", "pick", "candidates", "notes")}

            # From here on nothing is chosen any more.
            sh("apply-motion", motion=motion, candidate=found["pick"], key=found["key"], mine=True)
            trials = {clips[learn][1]: learn}
            for name in kept:
                clips[name] = follow(sh, motion, source(name), name, "Check")
                trials[clips[name][1]] = name
            print("Put in, and then held against the releases it never saw:")
            told = sh("check-motion", motion=motion)
            out["after"] = {}
            for one in told["trials"]:
                show(trials[one["trial"]], one)
                out["after"][trials[one["trial"]]] = one
            # What is there and what is read off, held against the same ones. The
            # settings are put back first, so it is the same search again.
            sh("take-back-motion", motion=motion)
            sh("edit-motion", motion=motion, change={"leave": {
                "basis": "Synthetic", "note": "Filmed in Blender by scripts/motion_clip.py", "share": True}})
            found = sh("match-motion", motion=motion)
            out["controls"] = {}
            print("And what else was played, held against them too:")
            for one in found["candidates"]:
                off_by = {trials[c["trial"]]: c["worst"] for c in one["check"]}
                out["controls"][one["name"]] = {"recipe": one["recipe"], "off": off_by}
                print(f"  {one['name']}: " + ", ".join(f"{k} {v:.2f}" for k, v in off_by.items()))
            out["followed"] = {}
            for name, (clip, _) in clips.items():
                truth = args.clips / f"{name}.truth.csv"
                if truth.exists():
                    lean = math.degrees(math.atan2(WINDOW[0], ARM - WINDOW[1]))
                    out["followed"][name] = off(sh, motion, clip, truth, lean)
                    print(f"  {name} was followed to {out['followed'][name]}")
        finally:
            sh.close()
    if args.json:
        args.json.write_text(json.dumps(out, indent=1) + "\n")


if __name__ == "__main__":
    main()

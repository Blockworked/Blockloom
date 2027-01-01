#!/usr/bin/env python3
"""Makes the examples of the motion-yard sample, as anybody's game would show
them: the real runtime plays each prop with settings that are only written
here, and what it does is rounded, loses some instants and is brought in.

    python3 res/samples/motion-yard/make.py          makes them again
    python3 res/samples/motion-yard/make.py --match  matches the ones that are
                                                     there and says how near

It needs target/debug/blockloom-shell (or BLOCKLOOM_SHELL) and a runtime
beside it.
"""

import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent

# What they are made with. Nothing in the sample says it.
TRUTH = {
    "Ball": {"Bounce": 0.74, "Drag": 0.18},
    "Sign": {"Mass": 2.6, "Stiffness": 5.2, "Damping": 0.42},
}
WEIGHT = {"mass": 2.0, "at": [0.0, -0.3, 0.0]}
NOTE = "Made by res/samples/motion-yard/make.py with Blockloom's own runtime. No real thing was watched."
SHARE = {"basis": "Synthetic", "note": NOTE, "share": True}

# Name, prop, and its trials: file, what it is for, how it is let go, a
# weight, seconds, and which instants nobody saw.
SETS = [
    ("Ball bounce", "Ball", ["Bounce", "Drag"], [
        ("drop-2m", "From 2 m", "Learn", 2.25, None, 3.0, range(40, 46)),
        ("drop-1m", "From 1 m", "Learn", 1.25, None, 2.5, ()),
        ("drop-3m", "From 3 m", "Check", 3.25, None, 3.5, ()),
    ]),
    ("Sign swing", "Sign", ["Mass", "Stiffness", "Damping"], [
        ("from-25", "From 25 degrees", "Learn", 25.0, None, 4.0, ()),
        ("with-weight", "With 2 kg on it", "Learn", 25.0, WEIGHT, 4.0, range(100, 112)),
        ("from-40", "From 40 degrees", "Check", 40.0, None, 4.0, ()),
    ]),
    # The same sign, with nothing to say how heavy it is.
    ("Sign without a weight", "Sign", ["Mass", "Stiffness", "Damping"], [
        ("from-25", "From 25 degrees", "Learn", 25.0, None, 4.0, ()),
        ("from-40", "From 40 degrees", "Check", 40.0, None, 4.0, ()),
    ]),
]


def check(cond, message):
    if not cond:
        sys.exit(f"motion-yard: {message}")


class Editor:
    def __init__(self, work):
        exe = os.environ.get("BLOCKLOOM_SHELL", str(ROOT / "target/debug/blockloom-shell"))
        env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(work / "data"))
        self.process = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)

    def __call__(self, name, /, **args):
        line = name + "".join(f" {k}={json.dumps(v)}" for k, v in args.items())
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()
        reply = json.loads(self.process.stdout.readline())
        check(reply["ok"], f"{name}: {reply.get('error')}")
        self.state = reply.get("state")
        return reply["result"]

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=60)


def parts(sh, name):
    sh("sync-status")
    actor = next(a for a in sh.state["project"]["actors"] if a["name"] == name)
    return actor, {c["component"]: c for c in actor["components"]}


def set_truth(sh, name):
    """Gives the prop the settings its examples are made with."""
    actor, own = parts(sh, name)
    truth = TRUTH[name]
    body = own["Rigidbody"]["rigidbody"]
    if name == "Ball":
        body["linear_damping"] = truth["Drag"]
        collider = own["Collider"]["collider"]
        collider["material_overrides"]["bounciness"] = truth["Bounce"]
        sh("set-collider", collider=collider)
    else:
        body["mass"] = {"mode": "Explicit", "mass": truth["Mass"]}
        hinge = own["Constraint"]["constraint"]
        hinge["motor"].update(stiffness=truth["Stiffness"], damping=truth["Damping"])
        sh("set-constraint", constraint=hinge)
    sh("set-rigidbody", actorId=actor["id"], rigidbody=body)


def rough(text, turns, unseen, rng):
    """What somebody with a screen recorder would have: fewer digits, a little
    off, and without the instants nobody saw."""
    track = json.loads(text)
    digits, off = (1, 0.05) if turns else (3, 0.001)
    track["samples"] = [
        [n, round(v + rng.uniform(-off, off), digits)]
        for n, v in track["samples"] if n not in unseen
    ]
    track["fuzz"] = 2 * off
    track["note"] = NOTE
    return json.dumps(track, separators=(",", ":"))


def make(sh, folder):
    for old in (folder / "references/motions").glob("*"):
        sh("delete-motion", motion=f"references/motions/{old.name}/{old.name}.blockmotion")
    for name in TRUTH:
        set_truth(sh, name)
    rng = random.Random(523)
    for name, prop, seek, trials in SETS:
        actor, _ = parts(sh, prop)
        turns = prop == "Sign"
        made = sh("create-motion", name=name, actor=actor["id"], follows="Turn" if turns else "Height")
        path = made["motion"]
        home = folder / Path(path).parent
        for _, title, role, start, load, seconds, _ in trials:
            how = {"name": title, "seconds": seconds, "role": role, "start": {"at": start, "speed": 0.0}}
            if load:
                how["load"] = load
            sh("record-motion", motion=path, how=how)
        ranges = {s["quantity"]: {"on": s["quantity"] in seek, "lo": s["lo"], "hi": s["hi"]}
                  for s in sh("read-motion", motion=path)["settings"]}
        sh("edit-motion", motion=path, change={"leave": SHARE, "ranges": ranges})
        doc = json.loads((folder / path).read_text())
        kept = HERE / Path(path).parent.name
        kept.mkdir(exist_ok=True)
        for trial, (file, *_, unseen) in zip(doc["trials"], trials):
            text = rough((home / trial["track"]["file"]).read_text(), turns, unseen, rng)
            (kept / f"{file}.blocktrack").write_text(text)
            trial["track"] = {"file": f"{file}.blocktrack", "sha256": sha(text)}
        doc["revision"] = 1
        (kept / Path(path).name).write_text(json.dumps(doc, indent=2) + "\n")
    print(f"Kept in {HERE}. Build the shell again to have them in the sample.")


def sha(text):
    import hashlib

    return hashlib.sha256(text.encode()).hexdigest()


def match(sh):
    for one in sh("list-motions")["motions"]:
        truth = TRUTH[one["prop"]]
        for always in (False, True):
            found = sh("match-motion", motion=one["motion"], how={"always": always})
            print(f"\n{one['name']}{' (searched)' if always else ''}: {found['standing']}, "
                  f"{found['plays']} plays, {found['took']} s")
            for c in found["candidates"]:
                worst = lambda held: " ".join(f"{h['worst']:.4f}/{h['usual']:.4f} {h['landings']['is']}" for h in held)
                print(f"  {c['id']:8} {c['recipe']} learn {worst(c['learn'])} check {worst(c['check'])}")
            print(f"  known {found['known']}")
            pick = next(c for c in found["candidates"] if c["id"] == found["pick"])
            print("  off from what it was made with: " + ", ".join(
                f"{q} {100 * (pick['recipe'][q] / v - 1):+.1f} percent" for q, v in truth.items() if q in pick["recipe"]))
            for note in found["notes"]:
                print(f"  note: {note}")
            if found["ask"]:
                print(f"  ask: {found['ask']}")


def main():
    with tempfile.TemporaryDirectory(prefix="motion-yard-") as temp:
        work = Path(os.environ.get("MOTION_YARD_WORK", temp))
        sh = Editor(work)
        try:
            sh("create-project", name="Yard", location=str(work), mode="ThreeD", sample="motion-yard")
            if "--match" in sys.argv:
                # The ones that are here, whatever the shell was built with.
                kept = work / "Yard/references/motions"
                shutil.rmtree(kept)
                shutil.copytree(HERE, kept, ignore=shutil.ignore_patterns("*.py"))
                match(sh)
            else:
                make(sh, work / "Yard")
        finally:
            sh.close()


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""How near matching a prop to an example comes, against setting it by hand
and against reading it straight off the trials.

Every round makes up settings nobody is told, records the prop with them in the
real runtime, makes the recordings rough, and matches them. What is compared is
the trial that was kept out, in what the panel shows too.

    python3 scripts/motion_bench.py [--rounds 4] [--tries 16] [--seed 7] [--out FILE]

"By hand" is a stand-in for a person and no more than that: one setting at a
time, a step up or down, kept when the worst trial got better, for so many
tries. Needs target/debug (or release, by BLOCKLOOM_SHELL) blockloom-shell with
blockloom-runtime beside it.
"""

import argparse
import importlib.util
import json
import random
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
_spec = importlib.util.spec_from_file_location("motion_yard", ROOT / "res/samples/motion-yard/make.py")
yard = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(yard)


# What the other props are before anybody matched them, and how they are let go.
OWN = {
    "Crate": {
        "follows": "Slide", "start": {"Friction": 0.6},
        "goes": [(0.0, 3.0, None, 2.5, "Learn"), (0.0, 5.0, None, 3.0, "Check")],
    },
    "Plate": {
        "follows": "Spring", "start": {"Mass": 1.0, "Stiffness": 60.0, "Damping": 1.0},
        "goes": [(0.2, 0.0, None, 3.0, "Learn"), (0.2, 0.0, {"mass": 1.0, "at": [0, 0, 0]}, 3.0, "Learn"),
                 (-0.35, 0.0, None, 3.0, "Check")],
    },
    "Lantern": {
        "follows": "Turn", "start": {"Bounce": 0.1, "Damping": 0.4},
        "goes": [(40.0, 0.0, None, 3.5, "Learn"), (62.0, 0.0, None, 3.5, "Check")],
    },
}


def thing(sh, name, size, at):
    own = sh("add-actor", shape="Cuboid", name=name)
    sh("set-actor-placement", actorId=own, placement={"position": at, "rotation": [0, 0, 0], "scale": 1.0})
    sh("set-actor-visual", actorId=own, visual={"shape": "Cuboid", "color": "#aa7733", "size": size})
    sh("add-collider", actorId=own, collider={"geometry": {"kind": "FromLook"}})
    return own


def build(sh):
    """The crate, the plate and the lantern, each by itself in the yard."""
    thing(sh, "Lane", [40, 1, 4], [0, -0.5, 30])
    thing(sh, "Post", [0.1, 1.4, 0.3], [-0.3, 0.7, 50])
    body = lambda mass: {"mass": {"mode": "Explicit", "mass": mass}, "angular_damping": 0.0}
    sh("set-rigidbody", actorId=thing(sh, "Crate", [0.5, 0.5, 0.5], [0, 0.25, 30]), rigidbody=body(3.0))
    plate = thing(sh, "Plate", [0.8, 0.1, 0.8], [0, 1, 40])
    sh("set-rigidbody", actorId=plate, rigidbody=body(1.0))
    sh("add-constraint", actorId=plate, constraint={"kind": "Slider", "axis": [0, 1, 0]})
    lantern = thing(sh, "Lantern", [0.3, 0.4, 0.3], [0, 1.2, 50])
    sh("set-rigidbody", actorId=lantern, rigidbody=body(1.5))
    sh("add-constraint", actorId=lantern, constraint={"kind": "Hinge", "axis": [0, 0, 1], "anchor": [0, 0.6, 0]})


def give(sh, prop, values):
    """Sets a prop up with these values."""
    if prop not in OWN:
        kept, yard.TRUTH[prop] = yard.TRUTH[prop], values
        yard.set_truth(sh, prop)
        yard.TRUTH[prop] = kept
        return
    actor, own = yard.parts(sh, prop)
    if "Mass" in values:
        body = own["Rigidbody"]["rigidbody"]
        body["mass"] = {"mode": "Explicit", "mass": values["Mass"]}
        sh("set-rigidbody", actorId=actor["id"], rigidbody=body)
    if "Friction" in values or "Bounce" in values:
        collider, mine = own["Collider"]["collider"], {}
        if "Friction" in values:
            mine = {"static_friction": values["Friction"], "dynamic_friction": values["Friction"]}
        if "Bounce" in values:
            mine |= {"bounciness": values["Bounce"], "bounce_combine": "Maximum"}
        collider["material_overrides"] = mine
        sh("set-collider", collider=collider)
    if "Damping" in values:
        joint = own["Constraint"]["constraint"]
        joint["motor"].update({"mode": "Position", "target": 0.0, "stiffness": values.get("Stiffness", 0.0),
                               "damping": values["Damping"]})
        sh("set-constraint", constraint=joint)


def truth(prop, rng):
    if prop == "Crate":
        return {"Friction": round(rng.uniform(0.08, 0.9), 3)}
    if prop == "Plate":
        mass = rng.uniform(0.8, 5.0)
        return {"Mass": round(mass, 3), "Stiffness": round(mass * rng.uniform(25, 120), 2),
                "Damping": round(mass * rng.uniform(0.4, 3.0), 3)}
    if prop == "Lantern":
        return {"Bounce": round(rng.uniform(0.3, 0.8), 3), "Damping": round(rng.uniform(0.02, 0.2), 3)}
    if prop == "Ball":
        return {"Bounce": round(rng.uniform(0.45, 0.9), 3), "Drag": round(rng.uniform(0.0, 0.6), 3)}
    mass = rng.uniform(0.8, 6.0)
    return {"Mass": round(mass, 3), "Stiffness": round(mass * rng.uniform(0.8, 6.0), 3),
            "Damping": round(mass * rng.uniform(0.08, 0.5), 3)}


def far(held):
    """The worst trial, as times what passes. A landing that is off counts for more."""
    return max((h["worst"] / h["near"] + (h["landings"].get("off", 0)) if not h["trouble"] else 99.0) for h in held)


def by_hand(sh, path, prop, start, tries):
    """Turns one knob after another, like somebody who watches and tries."""
    steps = {"Bounce": 0.15, "Drag": 0.2, "Friction": 0.15, "Mass": 1.5, "Stiffness": 1.6, "Damping": 1.6}
    now, size = dict(start), {q: 1.0 for q in start}
    ask = lambda values: far(sh("try-motion", motion=path, values=values)["learn"])
    best, used = ask(now), 1
    knobs, way, n = list(start), {q: 1 for q in start}, 0
    while used < tries:
        q = knobs[n % len(knobs)]
        better = False
        for _ in range(2):
            if used >= tries:
                break
            by = way[q] * size[q]
            to = now[q] * steps[q] ** by if steps[q] > 1 else now[q] + steps[q] * by
            to = min(max(to, 0.0), 1.0 if q == "Bounce" else 1e3)
            got, used = ask({**now, q: to}), used + 1
            if got < best:
                best, now, better = got, {**now, q: to}, True
                break
            way[q] = -way[q]
        if not better:
            size[q] /= 2
        n += 1
    return now


def one(sh, folder, prop, rng, name, tries):
    made = truth(prop, rng)
    actor, _ = yard.parts(sh, prop)
    if prop == "Ball":
        follows, start = "Height", {"Bounce": 0.3, "Drag": 0.0}
        goes = [(2.25, 0.0, None, 2.5, "Learn"), (1.25, 0.0, None, 2.0, "Learn"), (3.0, 0.0, None, 2.5, "Check")]
    elif prop == "Sign":
        follows, start = "Turn", {"Mass": 1.0, "Stiffness": 1.0, "Damping": 2.0}
        goes = [(25.0, 0.0, None, 4.0, "Learn"), (25.0, 0.0, yard.WEIGHT, 4.0, "Learn"), (40.0, 0.0, None, 4.0, "Check")]
    else:
        follows, start, goes = (OWN[prop][k] for k in ("follows", "start", "goes"))
    turns = follows == "Turn"
    path = sh("create-motion", name=name, actor=actor["id"], follows=follows)["motion"]
    give(sh, prop, made)
    for at, speed, load, seconds, role in goes:
        how = {"seconds": seconds, "role": role, "start": {"at": at, "speed": speed}}
        if load:
            how["load"] = load
        sh("record-motion", motion=path, how=how)
    # Back to how somebody would have it before they know.
    give(sh, prop, start)
    home = folder / Path(path).parent
    doc = json.loads((folder / path).read_text())
    for trial in doc["trials"]:
        file = home / trial["track"]["file"]
        text = yard.rough(file.read_text(), turns, (), rng)
        file.write_text(text)
        trial["track"]["sha256"] = yard.sha(text)
    (folder / path).write_text(json.dumps(doc))
    ranges = {"Mass": {"on": True, "lo": 0.25, "hi": 16.0}} if "Mass" in made else {}
    sh("edit-motion", motion=path, change={"leave": yard.SHARE, "ranges": ranges})
    begun = time.monotonic()
    hand = by_hand(sh, path, prop, start, tries)
    took = time.monotonic() - begun
    sh("try-motion", motion=path, values=hand)
    plain = sh("match-motion", motion=path)
    full = sh("match-motion", motion=path, how={"always": True})
    out = {"prop": prop, "made with": made, "hand seconds": round(took, 1), "rows": {}}
    picks = {"now": (plain, "now"), "hand": (plain, "hand"), "direct": (plain, "direct"),
             "match": (plain, plain["pick"]), "search": (full, full["pick"])}
    for row, (found, pick) in picks.items():
        c = next(c for c in found["candidates"] if c["id"] == pick)
        recipe = {**start, **c["recipe"]}
        kept = c["check"][0]
        out["rows"][row] = {
            "recipe": {q: recipe[q] for q in made},
            "off": {q: round(100 * (recipe[q] - v) / max(v, 0.1), 1) for q, v in made.items()},
            "learn": round(max(h["worst"] for h in c["learn"]), 4),
            "kept worst": round(kept["worst"], 4), "kept usual": round(kept["usual"], 4),
            "late": (kept.get("beat") or {}).get("latest"),
            "landings": kept["landings"]["is"], "passes": kept["worst"] <= kept["near"] and kept["landings"]["is"] != "Differs",
        }
    for row, found in (("match", plain), ("search", full)):
        out["rows"][row] |= {"standing": found["standing"], "plays": found["plays"], "looked": found["looked"],
                             "took": found["took"], "pick": found["pick"]}
        out["rows"][row]["range holds it"] = all(
            k["is"] not in ("Within", "Loose") or k["lo"] * 0.98 - 0.005 <= made[q] <= k["hi"] * 1.02 + 0.005
            for q, k in found["known"].items() if q in made)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=4)
    ap.add_argument("--tries", type=int, default=16)
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--props", default="Ball,Sign,Crate,Plate,Lantern")
    ap.add_argument("--out")
    args = ap.parse_args()
    rng, all_ = random.Random(args.seed), []
    with tempfile.TemporaryDirectory(prefix="motion-bench-") as temp:
        work = Path(temp)
        sh = yard.Editor(work)
        try:
            sh("create-project", name="Yard", location=str(work), mode="ThreeD", sample="motion-yard")
            build(sh)
            for n in range(args.rounds):
                for prop in args.props.split(","):
                    got = one(sh, work / "Yard", prop, rng, f"{prop} {n}", args.tries)
                    all_.append(got)
                    print(f"\n{prop} {n}, made with {got['made with']}", flush=True)
                    for row, r in got["rows"].items():
                        more = f"{r['standing']}, {r['plays']} plays, {r['took']} s, range holds it: {r['range holds it']}" if "plays" in r else ""
                        print(f"  {row:7} kept {r['kept worst']:8.4f} worst {r['kept usual']:8.4f} usual "
                              f"{r['landings']:8} {'passes' if r['passes'] else 'fails ':6} off {r['off']} {more}", flush=True)
        finally:
            sh.close()
    if args.out:
        Path(args.out).write_text(json.dumps(all_, indent=2))


if __name__ == "__main__":
    main()

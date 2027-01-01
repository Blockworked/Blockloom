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


def truth(prop, rng):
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
    steps = {"Bounce": 0.15, "Drag": 0.2, "Mass": 1.5, "Stiffness": 1.6, "Damping": 1.6}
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
            to = now[q] * steps[q] ** by if prop == "Sign" else now[q] + steps[q] * by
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
    made = yard.TRUTH[prop] = truth(prop, rng)
    actor, _ = yard.parts(sh, prop)
    start = {"Bounce": 0.3, "Drag": 0.0} if prop == "Ball" else {"Mass": 1.0, "Stiffness": 1.0, "Damping": 2.0}
    path = sh("create-motion", name=name, actor=actor["id"], follows="Turn" if prop == "Sign" else "Height")["motion"]
    yard.set_truth(sh, prop)
    if prop == "Ball":
        goes = [(2.25, None, 2.5, "Learn"), (1.25, None, 2.0, "Learn"), (3.0, None, 2.5, "Check")]
    else:
        goes = [(25.0, None, 4.0, "Learn"), (25.0, yard.WEIGHT, 4.0, "Learn"), (40.0, None, 4.0, "Check")]
    for at, load, seconds, role in goes:
        how = {"seconds": seconds, "role": role, "start": {"at": at, "speed": 0.0}}
        if load:
            how["load"] = load
        sh("record-motion", motion=path, how=how)
    # Back to how somebody would have it before they know.
    hidden = yard.TRUTH[prop]
    yard.TRUTH[prop] = start
    yard.set_truth(sh, prop)
    yard.TRUTH[prop] = hidden
    home = folder / Path(path).parent
    doc = json.loads((folder / path).read_text())
    for trial in doc["trials"]:
        file = home / trial["track"]["file"]
        text = yard.rough(file.read_text(), prop == "Sign", (), rng)
        file.write_text(text)
        trial["track"]["sha256"] = yard.sha(text)
    (folder / path).write_text(json.dumps(doc))
    ranges = {"Mass": {"on": True, "lo": 0.25, "hi": 16.0}} if prop == "Sign" else {}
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
    ap.add_argument("--props", default="Ball,Sign")
    ap.add_argument("--out")
    args = ap.parse_args()
    rng, all_ = random.Random(args.seed), []
    with tempfile.TemporaryDirectory(prefix="motion-bench-") as temp:
        work = Path(temp)
        sh = yard.Editor(work)
        try:
            sh("create-project", name="Yard", location=str(work), mode="ThreeD", sample="motion-yard")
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

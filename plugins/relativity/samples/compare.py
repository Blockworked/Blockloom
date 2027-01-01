#!/usr/bin/env python3
"""Edits both galleries the same way and says which one still tells the truth.

    python3 plugins/relativity/samples/compare.py <a folder to work in>

Each edit is made on the saved project through the shell, as a creator would
make it, and counted in fields and blocks touched. What the answers should be
is worked out here, by exact fractions and a search over beats, and taken
from neither gallery.
"""

import json
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from fractions import Fraction as F
from math import isqrt
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from kit import PLUGIN, ROOT, Shell, join, slot, var, verb, wait  # noqa: E402

TILE = 0.9
START = {
    "lamps": {"Amber": (-6, [1]), "Fern": (-2, [4]), "Cobalt": (6, [2])},
    "people": {"Bell": (1, []), "Ferry": (1, [(5, 3), (5, -3)]), "Vault": (-4, [])},
    "record": {"Vault": 5}, "length": 16,
}


# What is true, worked out on its own -------------------------------------

def where(person, t):
    x, legs = person
    x, at = F(x), F(0)
    for beats, tiles in legs:
        if t <= at:
            break
        part = min(t - at, F(beats))
        x += F(tiles) * part / beats
        at += beats
    return x


def arrives(x, t, person):
    """Halves the wait until the signal and the person are in one place."""
    low, high = F(t), F(t) + 400
    for _ in range(80):
        middle = (low + high) / 2
        if middle - t >= abs(where(person, middle) - x):
            high = middle
        else:
            low = middle
    return high.limit_denominator(1000)


def counted(person, until):
    """A carried clock, squared and rooted leg by leg."""
    total, at = 0.0, F(0)
    for beats, tiles in person[1]:
        part = min(until - at, F(beats))
        if part <= 0:
            break
        share = 1 - (F(tiles) / beats) ** 2
        scale = 10 ** 18
        total += float(part) * isqrt(int(share * scale * scale)) / scale
        at += beats
    return total + float(max(until - at, 0))


def first(pairs):
    least = min(number for _, number in pairs)
    names = [name for name, number in pairs if number == least]
    return names[0] if len(names) == 1 else "Together"


def truth(world):
    lamps, people = world["lamps"], world["people"]
    sent = {name: (x, F(str(beats[0]))) for name, (x, beats) in lamps.items()}
    some = [n for n in ("Amber", "Cobalt") if n in sent]
    speed = F(people["Ferry"][1][0][1], people["Ferry"][1][0][0]) if people["Ferry"][1] else F(0)
    late = world["record"]["Vault"]
    kept = all(arrives(*sent[n], people["Vault"]) >= late for n in some)
    meet = sum(beats for beats, _ in people["Ferry"][1])
    bell, ferry = counted(people["Bell"], F(meet)), counted(people["Ferry"], F(meet))
    return [
        first([(n, arrives(x, t, people["Bell"])) for n, (x, t) in sent.items()]),
        first([(n, t) for n, (_, t) in sent.items()]),
        first([(n, sent[n][1] - speed * sent[n][0]) for n in some]),
        "The same" if abs(bell - ferry) < 1e-9 else "Bell" if bell > ferry else "Ferry",
        first([(n, sent[n][1]) for n in some]) if kept else "No record can tell",
    ]


# The edits ----------------------------------------------------------------

def variable_blocks(scene, name):
    """Every block that gives a variable its first value."""
    for actor in scene["actors"]:
        for strand in actor["strands"]:
            first_block = strand["instructions"][0]["kind"]
            if first_block["type"] != "WhenStarted":
                continue
            for i, block in enumerate(strand["instructions"]):
                kind = block["kind"]
                if kind["type"] == "SetVariable" and kind["name"] == name and kind["value"]["kind"] == "Number":
                    yield actor["id"], strand["id"], i, kind


class Gallery:
    def __init__(self, source, name, into):
        self.folder = into / name
        shutil.copytree(source, self.folder)
        # Each shell wants a data folder to itself.
        self.data = into / f"{name}-data"
        shutil.copytree(source.parent / ".blockloom-data", self.data)
        self.sh = Shell(self.data)
        self.sh("open-project", path=str(self.folder))
        self.touched = 0
        self.reload()

    def reload(self):
        self.sh("save-project")
        self.file = next((self.folder / "assets/scenes").glob("*.blockscene"))
        self.scene = json.loads(self.file.read_text())
        self.ids = {a["name"]: a["id"] for a in self.scene["actors"]}

    def move(self, actor, tiles):
        found = next(a for a in self.scene["actors"] if a["id"] == self.ids[actor])
        place = next(c for c in found["components"] if c["component"] == "Place")["placement"]
        place["position"][0] = tiles * TILE
        self.sh("set-actor-placement", actorId=found["id"], placement=place)
        self.touched += 1

    def field(self, actor, kind, name, value):
        self.sh("set-property", target=f"actor:{self.ids[actor]}/plugin:{PLUGIN}/{kind}", path=name, value=value)
        self.touched += 1

    def variable(self, name, value):
        for actor, strand, i, kind in variable_blocks(self.scene, name):
            self.sh("select-actor", actorId=actor)
            self.sh("edit-instruction", strandId=strand, path=[{"index": i, "slot": None}],
                    instruction={**kind, "value": slot(value)})
            self.touched += 1
            return
        raise SystemExit(f"no block sets {name}")

    def answers(self):
        raise NotImplementedError


class Authored(Gallery):
    def answers(self):
        # Strands that read the answer key back through a test's reason.
        self.sh("select-actor", actorId=self.ids["Desk"])
        for i in range(1, 6):
            self.sh("paste-instructions", x=-900, y=i * 300, instructions=[
                {"type": "WhenTestRuns", "name": f"key {i}"}, wait(0.5),
                verb("fail_test", join("key=", var(f"key {i}")))])
        self.reload()
        exe = os.environ.get("BLOCKLOOM_RUNTIME") or next(
            str(p) for p in (ROOT / "target" / k / "blockloom-runtime" for k in ("release", "debug")) if p.exists())
        out = subprocess.run([exe, "--test", str(self.folder)], capture_output=True, text=True,
                             env=dict(os.environ, BLOCKLOOM_DATA_DIR=str(self.data))).stdout
        found = {}
        for line in out.splitlines():
            if line.startswith("{"):
                row = json.loads(line)
                reason = row["reason"]
                if row["name"].startswith("key ") and "key=" in reason:
                    found[row["name"]] = reason.split("key=", 1)[1]
        return [found.get(f"key {i}", "no answer") for i in range(1, 6)]


class Model(Gallery):
    def answers(self):
        self.sh("save-project")
        found = self.sh("plugin-call", command=f"{PLUGIN}/check", args={"puzzle": 0})
        if not found["ok"]:
            return " ".join(found.get("problems") or [q["wrong"] for q in found["questions"] if q["wrong"]])
        return [q["answer"] for q in found["questions"][:5]]


def world_with(**changes):
    made = {k: dict(v) if isinstance(v, dict) else v for k, v in START.items()}
    for path, value in changes.items():
        kind, _, name = path.partition("__")
        if name:
            made[kind][name] = value
        else:
            made[kind] = value
    return made


def nothing(_):
    pass


def refuse(why):
    def cannot(_):
        raise NotImplementedError(why)
    return cannot


def add_lamp(gallery):
    """Copies a lamp and sets the copy's own five fields."""
    made = gallery.sh("duplicate-actor", actorId=gallery.ids["Fern lamp"])
    gallery.reload()
    new = next(a for a in gallery.scene["actors"] if a["id"] not in gallery.ids.values() or a["name"].startswith("Fern lamp ")
               or (a["name"] != "Fern lamp" and "Fern lamp" in a["name"])) if not isinstance(made, dict) else made
    gallery.ids["Iris lamp"] = new["id"]
    gallery.sh("rename-actor", actorId=new["id"], name="Iris lamp")
    gallery.reload()
    gallery.move("Iris lamp", 3)
    for name, value in (("name", "Iris"), ("color", "#C58BFF"), ("glyph", "diamond"), ("flash", 0.5)):
        gallery.field("Iris lamp", "lamp", name, value)


EDITS = [
    ("As it came", world_with(), nothing, nothing),
    ("One flash moved", world_with(lamps__Amber=(-6, [3])),
     lambda g: g.field("Amber lamp", "lamp", "flash", 3), lambda g: g.variable("flash Amber", 3)),
    ("Sent together", world_with(lamps__Cobalt=(6, [1])),
     lambda g: g.field("Cobalt lamp", "lamp", "flash", 1), lambda g: g.variable("flash Cobalt", 1)),
    ("One lamp moved", world_with(lamps__Cobalt=(3, [2])),
     lambda g: g.move("Cobalt lamp", 3), lambda g: g.move("Cobalt lamp", 3)),
    ("Bell moved", world_with(people__Bell=(-3, []), people__Ferry=(-3, [(5, 3), (5, -3)])),
     lambda g: (g.move("Bell stand", -3), g.move("Ferry stand", -3)),
     lambda g: (g.move("Bell stand", -3), g.move("Ferry stand", -3))),
    ("Ferry goes faster", world_with(people__Ferry=(1, [(5, 4), (5, -4)])),
     lambda g: g.field("Ferry stand", "observer", "legs", [{"beats": 5, "tiles": 4}, {"beats": 5, "tiles": -4}]),
     lambda g: g.variable("ferry tiles", 4)),
    ("Ferry stays home", world_with(people__Ferry=(1, [(5, 0), (5, 0)])),
     lambda g: g.field("Ferry stand", "observer", "legs", [{"beats": 5, "tiles": 0}, {"beats": 5, "tiles": 0}]),
     lambda g: g.variable("ferry tiles", 0)),
    ("A full record", world_with(record__Vault=0),
     lambda g: g.field("Vault stand", "observer", "log_from", 0), lambda g: g.variable("record starts", 0)),
    ("Ferry waits on the way", world_with(people__Ferry=(1, [(4, 3), (3, 0), (4, -3)])),
     lambda g: g.field("Ferry stand", "observer", "legs",
                       [{"beats": 4, "tiles": 3}, {"beats": 3, "tiles": 0}, {"beats": 4, "tiles": -3}]),
     refuse("its blocks know one way out and one back")),
    ("Bell sets off too", world_with(people__Bell=(1, [(5, -2), (5, 2)])),
     lambda g: g.field("Bell stand", "observer", "legs", [{"beats": 5, "tiles": -2}, {"beats": 5, "tiles": 2}]),
     refuse("only Ferry has blocks for moving")),
    ("A fourth lamp", world_with(lamps__Iris=(3, [0.5])), add_lamp,
     refuse("a lamp is 12 actors, 9 variables and its own blocks in three places")),
]


# A setup the plugin won't open, since a question in it asks about nothing.
SAYS_NO = ["Ferry stays home"]


def one(args):
    title, world, model_edit, authored_edit, place, work = args
    want = truth(world)
    row = [title, want]
    into = work / title.replace(" ", "-").lower()
    into.mkdir()
    for kind, source, edit in (
        (Model, place / "observatory" / "Relativity observatory", model_edit),
        (Authored, place / "authored" / "Authored clock gallery", authored_edit),
    ):
        gallery = kind(source, kind.__name__, into)
        try:
            edit(gallery)
        except NotImplementedError as why:
            row.append((None, str(why)))
            continue
        row.append((gallery.touched, gallery.answers()))
    return row


def main():
    place = Path(sys.argv[1]).resolve()
    for name in ("observatory", "authored"):
        if not (place / name).exists():
            subprocess.run([sys.executable, str(HERE / name / "setup.py"), str(place / name)], check=True)
    work = place / "edits"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir()
    with ThreadPoolExecutor(3) as pool:
        rows = list(pool.map(one, [(*edit, place, work) for edit in EDITS]))
    shutil.rmtree(work)
    good = True
    print("| Edit | Plugin: fields changed | Right | Plain blocks: changed | Right |\n| --- | --- | --- | --- | --- |")
    for title, want, model, authored in rows:
        cells = []
        for touched, got in (model, authored):
            if touched is None:
                cells += ["can't", got]
                continue
            if isinstance(got, str):
                good &= title in SAYS_NO
                cells += [str(touched), f"says no: {got}"]
                continue
            right = sum(a == b for a, b in zip(got, want))
            good &= right == 5
            cells += [str(touched), f"{right} of 5" + ("" if right == 5 else f" ({got}, not {want})")]
        print(f"| {title} | {' | '.join(cells)} |")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())

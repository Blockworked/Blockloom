#!/usr/bin/env python3
"""Draws the sketched valley's two pictures and matches its graph to them.

    python3 res/samples/sketched-valley/make.py [--check]

Needs `target/debug/blockloom-shell` (or BLOCKLOOM_SHELL). It makes the sample
in a temporary folder, puts the pictures there and asks the editor's own two
commands the way the World generation panel does, then keeps what they wrote
here. Build the shell again afterwards, so the sample has the new files.

`--check` changes nothing here. It repeats the recorded match, reopens the
project, plays it, builds the game for this machine, looks through the build
for anything from `references` and plays what was built. That needs a
display, and Xvfb with a software Vulkan driver will do.
"""

import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time
import zlib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
# Metres a side, and metres a pixel.
SIZE, EVERY = 320, 2
LAKE, TOP = 15.0, 64.0
GRASS, MOSS, SAND, ROCK, WATER = (113, 143, 70), (72, 98, 47), (210, 188, 138), (126, 121, 112), (63, 118, 196)
UNKNOWN = (240, 240, 240)


def png(path, side, pixel):
    rows = b"".join(b"\0" + b"".join(bytes(pixel(x, y)) for x in range(side)) for y in range(side))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 9))
        + chunk(b"IEND", b"")
    )


def ground(x, z):
    """Fells with a tarn or two between them, in metres. Nothing here is the
    noise that worldgen uses, and no fit is told this."""
    a = math.sin(x / 41.0 + 1.7 * math.sin(z / 67.0)) * math.cos(z / 47.0 + 0.9 * math.sin(x / 83.0))
    b = 1.0 - math.hypot(math.sin((x + 0.6 * z) / 58.0 + 0.8 * math.sin(z / 39.0)), 0.3)
    c = math.sin((x - 1.4 * z) / 19.0) * math.cos((x + z) / 23.0)
    d = math.sin(x / 8.3 + z / 11.0) * math.cos(z / 7.1 - x / 13.0)
    return 26.0 + 11.0 * a + 21.0 * (b - 0.42) + 2.6 * c + 0.8 * d


def cover(x, z):
    # The corner somebody's hand was over.
    if x > 270 and z < 40:
        return UNKNOWN
    y = ground(x, z)
    if y < LAKE:
        return WATER
    if y < LAKE + 1.6:
        return SAND
    rise = max(abs(ground(x + 1, z) - ground(x - 1, z)), abs(ground(x, z + 1) - ground(x, z - 1)))
    if rise > 1.3:
        return ROCK
    wood = math.sin(x / 26.0 + 2.0 * math.sin(z / 49.0)) + math.cos(z / 31.0 + 1.1 * math.sin(x / 37.0))
    return MOSS if wood > 0.45 else GRASS


def draw(folder):
    side = SIZE // EVERY
    grey = lambda x, z: round(max(ground(x, z), LAKE) / TOP * 255)
    png(folder / "valley-heights.png", side, lambda x, z: (grey(x * EVERY, z * EVERY),) * 3)
    png(folder / "valley-map.png", side, lambda x, z: cover(x * EVERY, z * EVERY))


def die(message):
    sys.exit(f"sketched-valley: {message}")


def check(cond, message):
    if not cond:
        die(message)


class Editor:
    def __init__(self, work):
        exe = os.environ.get("BLOCKLOOM_SHELL", str(ROOT / "target/debug/blockloom-shell"))
        env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(work / "data"))
        self.process = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)

    def ask(self, line):
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def __call__(self, name, /, **args):
        reply = self.ask(name + "".join(f" {k}={json.dumps(v)}" for k, v in args.items()))
        check(reply["ok"], f"{name}: {reply.get('error')}")
        return reply["result"]

    def tool(self, name, /, **args):
        return self("plugin-call", command=f"blockloom.worldgen/{name}", args=args)

    def make(self, name, /, **args):
        """Looks at what a tool would write, then has exactly that written."""
        begun = time.monotonic()
        seen = self.tool(name, **args)
        print(f"\n== {name} {args['name']}, {time.monotonic() - begun:.1f} s\n{seen['summary']}")
        check(seen["review"], "there is nothing to create")
        self("plugin-apply-output", command=f"blockloom.worldgen/{name}", args=args, expected=seen["review"])

    def state(self):
        return self.ask("sync-status")["state"]

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=60)


def legend():
    names = ((GRASS, "Grass"), (MOSS, "Moss"), (SAND, "Sand"), (ROCK, "Rock"), (WATER, "water"))
    return [{"color": "#%02x%02x%02x" % c, "block": name} for c, name in names]


def match(sh, folder):
    # The tools only ever make new files.
    for old in (*(folder / "references").glob("valley.*"), folder / "assets/worlds/valley.blockgen"):
        old.unlink()
    draw(folder / "references")
    sh.make("add_reference", name="valley", note="Fells and tarns, drawn by hand.", **{"from": {
        "kind": "map", "picture": "references/valley-map.png", "legend": legend(), "width": SIZE,
        "every": EVERY, "x0": 0, "z0": 0, "heights": "references/valley-heights.png",
        "black": 0, "white": TOP, "relief": 32}})
    everywhere = {"must": True, "seeds": "every"}
    sh.make(
        "match_reference", name="valley", start="file", file="assets/worlds/country.blockgen", pick=1,
        examples=[{"file": "references/valley.blockref", "use": "fit"}],
        wants=[
            {"rule": "flat_spot", "x": -106, "z": 86, "within": 30, "size": 9, "uneven": 2, **everywhere},
            {"rule": "flat_spot", "x": 106, "z": -92, "within": 30, "size": 9, "uneven": 2, **everywhere},
            {"rule": "water", "x0": -160, "z0": -160, "x1": 159, "z1": 159, "least": 0, "most": 45, "must": False}],
    )


def played(sh, seconds):
    sh("run-project")
    deadline, first, moved = time.monotonic() + 600, None, 0
    while time.monotonic() < deadline and moved < seconds:
        state = sh.state()
        bad = [line for line in state.get("log", []) if line.get("level") == "error"]
        check(not bad, f"the game logged {bad[:3]}")
        clock = (state.get("status") or {}).get("time", 0)
        first = first or clock
        moved = clock - (first or 0)
        time.sleep(0.5)
    sh("stop-project")
    check(moved >= seconds, "the game did not run")
    print(f"Played for {moved:.0f} s of game time.")


def reopen(sh, folder):
    sh("close-project")
    sh("open-project", path=str(folder))


def verify(sh, folder):
    # The first opening writes a new project's blocks out as the editor would.
    reopen(sh, folder)
    graph = folder / "assets/worlds/valley.blockgen"
    before = {p: p.read_bytes() for p in folder.rglob("*") if p.is_file() and "assets" in p.parts}
    again = sh.tool("match_reference", name="again", again="references/valley.blockmatch", pick=1)
    check(again["output"].encode() == graph.read_bytes(), "the recorded match came out differently")
    reopen(sh, folder)
    check(all(p.read_bytes() == was for p, was in before.items()), "a file changed on reopening")
    print("Reopened, and the recorded match gives the same graph.")
    played(sh, 8)

    made = sh("build-game", path=str(folder.parent / "build"))
    root = Path(made["dir"])
    shipped = [p for p in root.rglob("*") if p.is_file()]
    game = [p for p in shipped if "game" in p.relative_to(root).parts]
    for name in ("valley.blockgen", "Inn.blockprefab", "Cottage.blockprefab"):
        check(any(p.name == name for p in game), f"{name} did not ship")
    marks = [b"valley-map", b"valley-heights", b"blockmatch\"", b"Fells and tarns"]
    for p in shipped:
        data = p.read_bytes()
        for mark in marks:
            check(mark not in data and mark.decode() not in p.name, f"{mark} shipped in {p}")
    print(f"Built {made['dir']}: {len(game)} game files, and nothing from references anywhere in it.")
    print(json.dumps(made))


def main():
    with tempfile.TemporaryDirectory(prefix="sketched-valley-") as temp:
        work = Path(os.environ.get("SKETCHED_VALLEY_WORK", temp))
        sh = Editor(work)
        try:
            sh("create-project", name="Valley", location=str(work), mode="ThreeD", sample="sketched-valley")
            folder = work / "Valley"
            if "--check" in sys.argv:
                verify(sh, folder)
                return
            (folder / "assets/worlds/country.blockgen").write_bytes((HERE / "country.blockgen").read_bytes())
            match(sh, folder)
            for part in ("assets/worlds/valley.blockgen", "references/valley.blockref", "references/valley.blockmatch",
                         "references/valley-map.png", "references/valley-heights.png"):
                (HERE / Path(part).name).write_bytes((folder / part).read_bytes())
            print(f"\nKept in {HERE}. Build the shell again to have them in the sample.")
        finally:
            sh.close()


if __name__ == "__main__":
    main()

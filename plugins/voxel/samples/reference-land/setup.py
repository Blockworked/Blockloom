#!/usr/bin/env python3
"""Make the reference land project: pictures in, a playable world out.

    python3 plugins/voxel/samples/reference-land/setup.py [projects folder] [--check]

Needs `target/debug/blockloom-shell` (or BLOCKLOOM_SHELL) and the sealed
voxel plugin in `target/plugins/com.blockworked.voxel` (`just voxel-plugin`).
It builds the project's runtime, since the editor's questions run in it.
`--check` also saves, reopens, repeats a match, plays and exports.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import draw  # noqa: E402
from stock_project import PLUGIN, command, finish, op, player, run, add_script  # noqa: E402

ROOT = HERE.parents[3]
SURVIVAL = HERE.parent / "mini-survival"
WORLD = f"{PLUGIN}/world"
# The camp somebody built by hand: a floor of planks that the land must meet.
CAMP = [96, 37, 96]
# The road to its door, drawn by hand from the west.
ROAD = [[18, 33, 58], [44, 33, 66], [66, 35, 60], [88, 36, 68], [101, 37, 80], [101, 37, 94]]


def die(message):
    sys.exit(f"reference-land: {message}")


def check(cond, message):
    if not cond:
        die(message)


def cabin(x, y, z):
    """Edits that build a cabin whose floor is at `y`, on stone footings."""
    return [
        f"fill {x} {y - 2} {z} {x + 6} {y - 1} {z + 6} stone",
        f"fill {x} {y} {z} {x + 6} {y} {z + 6} planks",
        f"fill {x} {y + 1} {z} {x + 6} {y + 3} {z + 6} planks",
        f"fill {x + 1} {y + 1} {z + 1} {x + 5} {y + 3} {z + 5} air",
        *[f"fill {x + a} {y} {z + b} {x + a} {y + 3} {z + b} wood" for a in (0, 6) for b in (0, 6)],
        f"fill {x + 3} {y + 1} {z} {x + 3} {y + 2} {z} air",
        *[f"set {x + a} {y + 2} {z + b} glow" for a, b in ((0, 3), (6, 3), (3, 6))],
        *[f"fill {x + i} {y + 4 + i} {z} {x + 6 - i} {y + 4 + i} {z + 6} wood" for i in range(4)],
    ]


class Project:
    def __init__(self, sh, folder, world):
        self.sh, self.folder, self.world = sh, folder, world

    def set_world(self, **changes):
        self.world.update(changes)
        self.sh("set-plugin-resource", resource=WORLD, payload=self.world)

    def ask(self, name, /, **args):
        return self.sh("plugin-call", command=f"{PLUGIN}/{name}", args=args)

    def make(self, command_name, /, **args):
        """Preview, then create exactly what was reviewed, as the panel does."""
        begun = time.monotonic()
        answer = self.ask(command_name, **args)
        took = time.monotonic() - begun
        print(f"\n== {command_name} {args['name']}, {took:.0f} s\n{answer['summary']}")
        check(answer["review"], "there is nothing to create")
        self.sh("plugin-apply-output", command=f"{PLUGIN}/{command_name}", args=args, expected=answer["review"])
        return answer

    def tops(self, side):
        """Ground heights of the world's graph with nothing standing on it."""
        graph = json.loads((self.folder / self.world["worldgen_file"]).read_text())
        for biome in graph["biomes"]:
            biome.pop("props", None)
        got = self.ask("preview_worldgen", text=json.dumps(graph), view="map", x0=0, x1=side, z0=0, z1=side)
        return lambda x, z: got["heights"][z * side + x]


def village(project):
    """Nine cabins in loose rows, each on dry and fairly level ground."""
    side = 160
    top = project.tops(side)
    spots = []
    for gz in range(3):
        for gx in range(3):
            best = None
            for x in range(gx * 53 + 4, gx * 53 + 34):
                for z in range(gz * 53 + 4, gz * 53 + 34):
                    under = [top(x + a, z + b) for a in range(0, 8, 2) for b in range(-1, 8, 2)]
                    if min(under) < 21:
                        continue
                    far = abs(x - gx * 53 - 18) + abs(z - gz * 53 - 18)
                    rank = ((max(under) - min(under)) * 6 + far, x, z, max(under) + 1)
                    best = min(best, rank) if best else rank
            if best:
                spots.append((best[1], best[3], best[2]))
    check(len(spots) >= 6, f"only {len(spots)} places for a cabin")
    project.set_world(edits=[line for s in spots for line in cabin(*s)])
    x, y, z = spots[0]
    project.make(
        "capture_selection", name="cabin", **{"from": [x, y - 2, z], "to": [x + 6, y + 7, z + 6]},
        pivot=[x + 3, y - 2, z + 3], opening=False, opening_from=[0, 0, 0], opening_to=[0, 0, 0], leave=[],
    )
    return len(spots)


def build(sh, folder):
    draw.draw(folder / "references")
    world = json.loads((SURVIVAL / "world.json").read_text())
    world.update(size=[224, 80, 224])
    sh("set-background", color="#9cc4e4")
    project = Project(sh, folder, world)
    project.set_world()

    legend = [{"color": "#%02x%02x%02x" % c, "block": b}
              for c, b in ((draw.GRASS, "grass"), (draw.SAND, "sand"), (draw.WATER, "water"))]
    project.make("add_reference", name="valley", note="Round downs with ponds.", **{"from": {
        "kind": "map", "picture": "references/valley-map.png", "legend": legend, "width": draw.SIZE,
        "every": 1, "x0": 0, "z0": 0, "heights": "references/valley-heights.png",
        "black": 0, "white": 63.75, "relief": 32}})
    built = village(project)
    seen = project.make("add_reference", name="village", note="", **{"from": {
        "kind": "world", "x0": 0, "z0": 0, "x1": 159, "z1": 159, "every": 1,
        "stamps": ["assets/stamps/cabin.blockstamp"], "things": []}})
    kept = json.loads((folder / "references/village.blockref").read_text())
    check(len(kept["stamps"]) == built, f"{len(kept['stamps'])} of {built} cabins found: {seen['summary']}")
    project.make("add_reference", name="skyline", note="", **{"from": {
        "kind": "view", "picture": "references/skyline.png", "across": 70, "horizon": 62, "eye": 2,
        "legend": [{"color": "#8fb8e0", "block": "sky"}, {"color": "#787a80", "block": "stone"}]}})
    project.set_world(edits=[])

    x, y, z = CAMP
    valley = {"file": "references/valley.blockref", "use": "fit"}
    everywhere = {"must": True, "seeds": "every"}
    project.make(
        "match_reference", name="valley", start="any", pick=1,
        examples=[valley, {"file": "references/village.blockref", "use": "stamps"}],
        wants=[
            {"rule": "route", "from_x": 60, "from_z": 60, "to_x": x + 5, "to_z": z - 3, **everywhere},
            {"rule": "flat_spot", "x": 60, "z": 60, "within": 48, "size": 7, "uneven": 1, **everywhere},
            {"rule": "water", "x0": 0, "z0": 0, "x1": 223, "z1": 223, "least": 1, "most": 45, **everywhere}],
        hold=[{"from": [x, y, z], "to": [x + 10, y + 8, z + 10], "ease": 14}],
        ways=[{"points": ROAD, "width": 3, "ease": 9, "block": "dirt"}],
    )
    project.make("match_reference", name="meadow", start="file", file="assets/worlds/survival.blockgen",
                 examples=[valley], pick=1)
    project.make("match_reference", name="peaks", start="any", pick=1,
                 examples=[{"file": "references/skyline.blockref", "use": "fit"}])

    # The camp goes back where the land now meets it.
    project.set_world(worldgen_file="assets/worlds/valley.blockgen", edits=[
        f"fill {x} {y - 1} {z} {x + 10} {y - 1} {z + 10} planks",
        *cabin(x + 2, y, z + 3),
        f"fill {x} {y} {z} {x} {y + 1} {z + 10} wood"])
    return project


def verify(sh, project, folder, args):
    before = {p.relative_to(folder): p.read_bytes() for p in (folder / "assets/worlds").iterdir()}
    sh("close-project")
    sh("open-project", path=str(folder))
    after = {p.relative_to(folder): p.read_bytes() for p in (folder / "assets/worlds").iterdir()}
    check(before == after, "a graph changed on reopening")
    again = project.ask("match_reference", name="again", again="references/valley.blockmatch", pick=1)
    check(again["output"].encode() == before[Path("assets/worlds/valley.blockgen")],
          "the recorded match came out differently")
    print("\nReopened, and the recorded match gives the same graph.")

    sh("run-project")
    deadline, first, moved = time.monotonic() + 240, None, 0
    while time.monotonic() < deadline and moved < 8:
        state = sh.state()
        bad = [line for line in state.get("log", []) if line.get("level") == "error"]
        check(not bad, f"the game logged {bad[:3]}")
        clock = (state.get("status") or {}).get("time", 0)
        first = first or clock
        moved = clock - (first or 0)
        time.sleep(0.5)
    sh("stop-project")
    check(moved >= 8, "the game did not run")
    print(f"Played for {moved:.0f} s of game time.")

    made = sh("build-game", path=str(folder.parent / "build"))
    marks = [b"valley-map", b"valley-heights", b"skyline", b"blockref", b"blockmatch", b"Round downs"]
    root = Path(made["dir"])
    shipped = [p for p in root.rglob("*") if p.is_file()]
    game = [p for p in shipped if "game" in p.relative_to(root).parts]
    check(any(p.name == "valley.blockgen" for p in game), "the graph did not ship")
    # The plugin's own form names its file types, so its folder isn't content.
    for p in (p for p in game if "plugins" not in p.relative_to(root).parts):
        data = p.read_bytes()
        for mark in marks:
            check(mark not in data and mark.decode() not in str(p.relative_to(root)), f"{mark} shipped in {p}")
    print(f"Built {made['dir']}: {len(game)} game files, none of them from references.")
    return made


def main():
    argv = [a for a in sys.argv[1:] if not a.startswith("--")]
    location = Path(argv[0] if argv else Path.home() / "Blockloom/projects").resolve()
    plugin = ROOT / "target/plugins" / PLUGIN
    if not (plugin / "plugin.json").exists():
        die(f"seal the voxel plugin into {plugin} first (just voxel-plugin)")
    folder = location / "Reference Land"
    check(not folder.exists(), f"{folder} is already there: move it or choose another folder")
    location.mkdir(parents=True, exist_ok=True)
    exe = os.environ.get("BLOCKLOOM_SHELL", str(ROOT / "target/debug/blockloom-shell"))
    env = dict(os.environ)
    env.setdefault("BLOCKLOOM_DATA_DIR", str(location / ".blockloom-data"))
    process = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)

    def sh(name, /, **args):
        return command(process, name, **args)

    def state():
        process.stdin.write("sync-status\n")
        process.stdin.flush()
        return json.loads(process.stdout.readline())["state"]

    sh.state = state

    try:
        sh("create-project", name="Reference Land", location=str(location), mode="ThreeD")
        shutil.copytree(SURVIVAL / "assets", folder / "assets", dirs_exist_ok=True)
        sh("plugin-install", id=PLUGIN, source=f"path:{plugin}")
        actor = player(sh, folder, [99, 42, 92], "first")
        add_script(sh, 0, {"type": "WhenActionPressed", "action": "Fire"}, run("break_voxel", *aim()))
        sh("save-project")
        print("Building the project's runtime.", flush=True)
        finish(sh, folder, actor)
        project = build(sh, folder)
        sh("save-project")
        if "--check" in sys.argv:
            verify(sh, project, folder, argv)
        print(f"\nmade {folder}")
    finally:
        process.stdin.close()
        process.wait(timeout=60)


def aim():
    return [op("CameraPosition", {"kind": "Text", "value": a}) for a in "XYZ"] + [
        op("CameraDirection", {"kind": "Text", "value": a}) for a in "XYZ"] + [6]


if __name__ == "__main__":
    main()

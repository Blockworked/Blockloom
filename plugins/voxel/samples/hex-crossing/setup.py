#!/usr/bin/env python3
"""Build a six-neighbour crossing over a cubic VOXEL landscape."""

import argparse
import copy
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import uuid

from stone import stone

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from stock_project import PLUGIN, command, create, finish

RADIUS = 0.9
YAW = math.radians(15)
ORIGIN = (0., 0.1)


def center(q, r, y=0.):
    x, z = math.sqrt(3) * (q + r / 2), 1.5 * r
    return [ORIGIN[0] + RADIUS * (x * math.cos(YAW) - z * math.sin(YAW)), y,
            ORIGIN[1] + RADIUS * (x * math.sin(YAW) + z * math.cos(YAW))]


def island():
    colors = {"sea": "#214D63", "shoal": "#327888", "reef": "#51A3A3",
              "shale": "#4F5863", "turf": "#52857A", "moss": "#639980"}
    edits = ["fill -32 -3 -32 31 -3 31 sea"]
    for z in range(-10, 11):
        for radius, depth, rock in [(11, -3, "shoal"), (10, -3, "reef"), (9, -2, "shale"),
                                    (8, -1, "turf")]:
            if abs(z + 0.5) >= radius:
                continue
            x = round(math.sqrt(radius ** 2 - (z + 0.5) ** 2))
            edits.append(f"fill {-x} {depth} {z} {x - 1} {depth} {z} {rock}")
            if rock == "turf":
                for end in (-x, x - 1):
                    if (end + z) % 3:
                        edits.append(f"set {end} {depth} {z} moss")
    edits.extend(["set 1 0 0 stone", "set 1 1 0 glow"])
    return {"blocks": [json.dumps({"name": name, "id": i, "color": color})
                       for i, (name, color) in enumerate(colors.items(), 60)], "edits": edits}


def lay_stones(folder):
    # Duplicate the two script-free props in one pass over this new, closed project.
    path, = (folder / "assets/scenes").glob("*.blockscene")
    scene = json.loads(path.read_text())
    templates = {a["name"]: a for a in scene["actors"]}
    for q in range(-4, 5):
        for r in range(-4, 5):
            if abs(q + r) > 4 or (q, r) in ((1, 0), (-4, 0)):
                continue
            for name, height in [("Stone", 0), ("Mark", 0.065)]:
                actor = copy.deepcopy(templates[f"{name} -4 0"])
                actor.update(id=uuid.uuid4().hex, name=f"{name} {q} {r}")
                place = next(c for c in actor["components"] if c["component"] == "Place")
                place["placement"]["position"] = center(q, r, height)
                scene["actors"].append(actor)
    path.write_text(json.dumps(scene, indent=2) + "\n")


def setup(proc, args):
    def sh(cmd, **values):
        return command(proc, cmd, **values)

    folder = create(sh, args, None)
    sh("save-project")
    for scene in (folder / "assets/scenes").glob("*.blockscene"):
        for old in json.loads(scene.read_text())["actors"]:
            sh("remove-actor", actorId=old["id"])
    sh("set-camera", camera={"position": [0, 12.8, 7.2], "look_at": [0, 0, 0.25]})
    sh("set-plugin-resource", resource=PLUGIN + "/world", payload={
        "min_cell": [-32, -32, -32], "size": [64, 64, 64], "origin": [0, -0.25, 0],
        "preset": "empty", "surface": "cubes", "solid": True, "streamed": False,
        "ticks": False, "lighting": False, "voxel_size": 1,
        **island(),
    })

    def actor(name, position, visual, yaw=0.):
        result = sh("add-actor", name=name, shape="Cuboid")
        key = result["id"] if isinstance(result, dict) else result
        sh("set-actor-physics", actorId=key, physics={"body": "None"})
        sh("set-actor-visual", actorId=key, visual=visual)
        sh("set-actor-placement", actorId=key, placement={"position": position, "rotation": [0, yaw, 0]})
        return key

    def cube(name, position, size, color, yaw=0.):
        return actor(name, position, {"shape": "Cuboid", "size": size, "color": color}, yaw)

    file = "assets/models/Stone.glb"
    stone(folder / file, YAW, RADIUS)
    actor("Stone -4 0", center(-4, 0),
          {"shape": "Model", "path": file, "scale": [1, 1, 1], "tint": "#FFFFFF"})
    cube("Mark -4 0", center(-4, 0, 0.065), [0.32, 0.06, 0.32], "#244351", 45)

    def barrier(name, a, b, color):
        x, _, z = center(*a)
        dx, _, dz = center(*b)
        cube(name, [(x + dx) / 2, 0.17, (z + dz) / 2], [0.14, 0.38, RADIUS], color,
             -math.degrees(math.atan2(dz - z, dx - x)))

    barrier("Barrier", (-1, 0), (0, 0), "#DE552D")
    for r in range(-3, 0):
        barrier(f"Ridge {r}", (-1, r), (0, r), "#654953")
        barrier(f"Spur {r}", (-1, r), (0, r - 1), "#654953")
    cube("Target", center(-4, 2, 0.23), [0.18, 0.2, 0.18], "#FF6D24", 45)
    cube("Mast", center(4, -2, 0.67), [0.08, 1.34, 0.08], "#4D3640")
    flag = center(4, -2, 1.13)
    flag[0] += 0.28
    cube("Flag", flag, [0.58, 0.41, 0.08], "#FF5B31")
    cube("Guide", [0., 0.15, -7.3], [0.15, 0.15, 0.15], "#BCCFC9")
    pawn = actor("Courier", center(-4, 2, 0.46), {"shape": "Sphere", "radius": 0.39, "color": "#FF642C"})
    sh("select-actor", actorId=pawn)
    sh("add-plugin-component", actorId=pawn, component=PLUGIN + "/viewer", payload={})
    sh("create-variable", name="Crossing", scope="actor")
    for name, key, pad in [
        ("East", "D", "dpadright"), ("West", "A", "dpadleft"),
        ("North west", "W", "lefttrigger"), ("North east", "E", "righttrigger"),
        ("South west", "Z", "lefttrigger2"), ("South east", "X", "righttrigger2"),
        ("Confirm", "space", "south"), ("Paint", "P", "east"), ("Cut", "T", "rightthumb"),
        ("Restore", "U", "leftthumb"), ("Barrier", "G", "west"), ("Help", "H", "north"),
    ]:
        sh("create-input-action", name=name)
        for binding in (key, f"gamepad:{pad}"):
            sh("add-input-binding", name=name, binding=binding)
    sh("create-script", actorId=pawn)
    sh("save-project")
    sh("close-project")
    write_courier(folder)
    lay_stones(folder)
    sh("open-project", path=str(folder))
    sh("select-actor", actorId=pawn)
    finish(sh, folder, pawn)


def write_courier(folder):
    # This new project has exactly one script. Keep multiline Rust out of the shell's line parser.
    script, = (folder / "assets/scripts").glob("*.rs")
    source = ("mod board {\n" + (HERE / "board.rs").read_text() + "\n}\n"
              f"const PLANE: board::Plane = board::Plane {{ origin:[{ORIGIN[0]}, {ORIGIN[1]}], "
              f"radius:{RADIUS}, yaw:{YAW} }};\n" + (HERE / "play.rs").read_text())
    script.write_text(source, encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    parser.add_argument("--name", default="Hex crossing")
    args = parser.parse_args()
    with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        setup(process, args)


if __name__ == "__main__":
    main()

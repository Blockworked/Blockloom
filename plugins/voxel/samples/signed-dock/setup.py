#!/usr/bin/env python3
"""Create a new signed-coordinate test project from a sealed VOXEL package."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

PLUGIN = "com.blockworked.voxel"
HERE = Path(__file__).resolve().parent


def slot(value):
    if isinstance(value, dict):
        return value
    return {"kind": "Text" if isinstance(value, str) else "Number", "value": value}


def op(name, *args):
    return {"kind": "Op", "op": name, "args": [slot(x) for x in args], "saved": slot(0)}


def run(name, *args):
    return {"type": "PluginBlock", "plugin": PLUGIN, "block": name,
            "args": [slot(x) for x in args]}


def stroke(*operations):
    return run("voxel_stroke", json.dumps(operations, separators=(",", ":")))


def lamp(cell):
    return (
        {"op": "place", "cell": cell, "material": "stone"},
        {"op": "chip", "cell": cell, "region": [[1, 2, 1], [7, 8, 7]]},
        {"op": "embed", "cell": cell, "region": [[3, 2, 3], [5, 8, 5]], "material": "lamp"},
        {"op": "pour", "cell": cell, "sub": [1, 2, 1], "material": "water", "amount": 96},
    )


def command(process, command_name, **args):
    line = command_name + "".join(f" {k}={json.dumps(v)}" for k, v in args.items())
    process.stdin.write(line + "\n")
    process.stdin.flush()
    reply = json.loads(process.stdout.readline())
    if not reply["ok"]:
        raise RuntimeError(f"{command_name}: {reply['error']}")
    return reply["result"]


def terrain(control):
    edits = [
        "fill -32 0 -24 31 0 23 grass",
        "fill -26 0 0 15 0 15 wood",
        "fill -26 0 9 -12 0 14 stone",
        "fill -8 1 -9 -8 5 -9 wood",
        "fill -10 5 -11 -6 6 -7 leaves",
        "fill -9 7 -10 -7 7 -8 leaves",
        "fill 3 1 -12 5 7 -10 stone",
        "fill 10 1 -12 12 7 -10 stone",
        "fill 3 7 -12 12 8 -10 wood",
        "fill 5 9 -12 10 9 -10 stone",
        "fill 7 10 -11 8 11 -11 glow",
        "fill -24 1 -16 -14 5 -4 stone",
        "fill -23 1 -14 -15 4 -3 air",
        "fill -1 1 -4 0 1 -3 wood",
        "fill 5 1 4 8 1 7 wood",
        "fill -3 1 -1 2 1 -1 stone",
        "shape -3 1 -1 slab", "shape -2 1 -1 stair north",
        "shape 1 1 -1 ramp north", "shape 2 1 -1 post",
        "fill -1 0 -112 0 0 112 stone",
        "fill 64 0 -96 95 0 -65 grass",
        "fill 69 1 -85 71 12 -83 wood",
        "fill 80 1 -85 82 12 -83 wood",
        "fill 69 12 -85 82 14 -83 stone",
        "fill 64 1 -75 64 7 -75 wood",
        "fill 61 6 -78 67 9 -72 leaves",
    ]
    if control:
        edits.extend(["shape -1 1 -1 stair east", "shape 0 1 -1 ramp west"])
    else:
        edits.extend(["set -1 1 -1 corner[facing=north]", "set 0 1 -1 roof[facing=west]"])
    return edits


def make(process, args):
    def sh(name_, **fields):
        return command(process, name_, **fields)

    location = args.folder.resolve()
    if (location / args.name).exists():
        raise RuntimeError("Project already exists: choose a new name")
    location.mkdir(exist_ok=True, parents=True)
    project = sh("create-project", name=args.name, location=str(location), mode="ThreeD")
    folder = Path(project["path"] if isinstance(project, dict) and "path" in project else location / args.name)
    package = folder / "plugins" / PLUGIN
    shutil.copytree(args.package, package)
    if not args.control:
        shutil.copytree(HERE / "assets", folder / "assets", dirs_exist_ok=True)
    sh("plugin-install", id=PLUGIN, source=f"path:plugins/{PLUGIN}", offline=True)
    settings = {
        "min_cell": [-128, 0, -128], "size": [256, 32, 256],
        "seed": 221, "preset": "empty", "surface": "cubes", "solid": True,
        "voxel_size": 1, "streamed": True, "stream_radius": 1, "vertical_radius": 0,
        "max_pages": 12, "pages_per_tick": 4, "stream_center": [-0.5, 2, 6.5],
        "render_distance": 32, "distant_chunks": args.far, "visual_lod": args.far > 0,
        "lighting": False, "ticks": False, "persistent": True, "save_slot": "dock",
        "edits": terrain(args.control),
    }
    if not args.control:
        settings["block_set"] = "assets/blocks/dock.blockset"
        settings["blocks"] = [
            json.dumps({"name": "lamp", "id": 30, "color": "#ffd069", "emission": 6,
                        "embed": {"into": ["*"]}}),
            json.dumps({"name": "water", "id": 20, "color": "#457be7",
                        "layer": "translucent", "fluid": {"rate": 4}}),
        ]
        settings["ticks"] = args.ticks
    sh("set-plugin-resource", resource=f"{PLUGIN}/world", payload=settings)
    result = sh("add-actor", shape="Capsule", name="Walker")
    actor = result["id"] if isinstance(result, dict) else result
    sh("save-project")
    for scene in (folder / "assets/scenes").glob("*.blockscene"):
        for other in json.loads(scene.read_text())["actors"]:
            if other["id"] != actor:
                sh("remove-actor", actorId=other["id"])
    sh("rename-actor", actorId=actor, name="Walker")
    sh("apply-player-preset", actorId=actor, preset=f"{args.camera}-person-3d")
    sh("set-actor-placement", actorId=actor, placement={"position": [-0.5, 2.08, 6.5]})
    sh("add-plugin-component", actorId=actor, component=f"{PLUGIN}/viewer", payload={})
    sh("select-actor", actorId=actor)

    def strand(i, action, *body):
        made = sh("add-strand", x=0, y=185 * i,
                  instruction={"type": "WhenActionPressed", "action": action})
        sid = made["id"] if isinstance(made, dict) else made
        for index, instruction in enumerate(body, 1):
            sh("add-instruction", strandId=sid, path=[{"index": index, "slot": None}], instruction=instruction)

    aim = [op("CameraPosition", a) for a in "XYZ"] + [op("CameraDirection", a) for a in "XYZ"] + [9]
    if args.control:
        strand(0, "Fire", run("break_voxel", *aim))
        strand(1, "Interact", run("place_voxel", *aim, "wood"))
        beacon = run("set_voxel", 7, 11, -11, "air")
    else:
        def pick(fluids=False):
            return op("PluginRead", PLUGIN, "voxel_surface", *aim,
                      op("True" if fluids else "False"), op("True"))

        strand(0, "Fire", run("voxel_surface_edit", "remove", pick(), "stone"))
        strand(1, "Interact", run("voxel_surface_edit", "place", pick(), "corner[facing=east]"))
        beacon = stroke({"op": "remove", "cell": [7, 11, -11]})
    deck = op("PluginRead", PLUGIN, "voxel_assembly_id", "deck")
    bindings = [
        ("Edit landmark", "L", [beacon]),
        ("Launch deck", "G", [run("assemble_voxels", 5, 1, 4, 8, 2, 7, "deck", "kinematic")]),
        ("Move deck", "M", [run("travel_voxel_assembly", deck, 0, 0, 2, 36, 2, op("True"))]),
    ]
    if not args.control:
        deck_pick = op("PluginRead", PLUGIN, "voxel_surface",
                       6.5, 6, 5.5, 0, -1, 0, 8, op("False"), op("True"))
        cargo = [
            *lamp([1, 1, 1]),
            {"op": "place", "cell": [2, 1, 1], "material": "corner[facing=south]"},
            {"op": "place", "cell": [2, 1, 2], "material": "roof[facing=east]"},
        ]
        bindings.extend([
            ("Load deck", "T", [run("voxel_member_stroke", deck_pick,
                                     json.dumps(cargo, separators=(",", ":")))]),
            ("Turn deck", "R", [run("travel_voxel_assembly", deck, 0, 0, 0, 90, 1, op("False"))]),
            ("Dock deck", "O", [run("dock_voxel_assembly", deck)]),
            ("Undo stroke", "U", [run("voxel_history", "undo")]),
            ("Redo stroke", "Y", [run("voxel_history", "redo")]),
            ("Place pocket lamp", "J", [stroke(*lamp([-2, 1, 2]))]),
            ("Chip surface", "C", [run("voxel_surface_edit", "chip", pick(), "stone")]),
            ("Place source", "B", [run("voxel_surface_edit", "source", pick(), "water")]),
            ("Drain source", "N", [run("voxel_surface_edit", "drain", pick(True), "water")]),
            ("Cut two holes", "K", [stroke({"op": "remove", "cell": [-6, 0, 4]},
                                             {"op": "remove", "cell": [2, 0, 4]})]),
        ])
    for index, (name, key, script) in enumerate(bindings, 2):
        sh("create-input-action", name=name)
        sh("add-input-binding", name=name, binding=key)
        strand(index, name, *script)
    sh("save-project")
    sh("plugin-sync", offline=True)
    runtime = sh("build-project-runtime")
    print(json.dumps({"project": str(folder), "actor": actor, "runtime": runtime}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    parser.add_argument("--name", default="Signed dock")
    parser.add_argument("--control", action="store_true", help="Use only legacy stock shapes")
    parser.add_argument("--ticks", action="store_true", help="Let water flow in the custom world")
    parser.add_argument("--camera", choices=["first", "third"], default="first")
    parser.add_argument("--far", type=int, choices=range(0, 9), default=0)
    args = parser.parse_args()
    if not (args.package / "plugin.json").is_file():
        parser.error("Missing sealed VOXEL package: point --package at the folder containing plugin.json")
    with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        make(process, args)


if __name__ == "__main__":
    main()

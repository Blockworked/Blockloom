#!/usr/bin/env python3
"""Create a builder or quarry game with one installed VOXEL package."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from stock_project import PLUGIN, add_script, command, create, finish, op, player, run, slot


def report(action, name):
    info = op("PluginRead", PLUGIN, "voxel_edit_info", 0)
    return [
        action,
        {"type": "Wait", "duration": slot(0.01)},
        {"type": "Say", "text": op("Join", name + " ", op("RecordField", "status", info))},
    ]


def tools(game, rules):
    def use(name, ray):
        hit = op("PluginRead", PLUGIN, "voxel_surface", *ray, 12, op("False"), op("True"))
        rule = json.dumps(rules[name], separators=(",", ":"))
        return report(run("voxel_surface_rule", hit, rule), name)

    camera = [op("CameraPosition", a) for a in "XYZ"] + [op("CameraDirection", a) for a in "XYZ"]
    if game == "builder":
        return [
            ("Fire", None, use("Chisel", camera)),
            ("Interact", None, use("Floor", camera)),
            ("Fit left board", "K", use("Floor", [-0.5, 1.125, 3.5, 0, 0, -1])),
            ("Fit right board", "L", use("Floor", [0.5, 1.125, 3.5, 0, 0, -1])),
            ("Finish roof", "G", use("Roof", [0.5, 6, -2.5, 0, -1, 0])),
            ("Notch left board", "H", use("Chisel", [-0.56, 4, -0.56, 0, -1, 0])),
        ]
    return [
        ("Fire", None, use("Drill", camera)),
        ("Interact", None, use("Unpack", camera)),
        ("Drill orange vein", "K", use("Drill", [-0.5, 2.5, 4.5, 0, 0, -1])),
        ("Drill blue vein", "L", use("Drill", [1.5, 2.5, 4.5, 0, 0, -1])),
        ("Drill second orange vein", "J", use("Drill", [-2.5, 2.5, 4.5, 0, 0, -1])),
        ("Unpack tray", "B", use("Unpack", [2.5, 4, 1.5, 0, -1, 0])),
    ]


def make(process, args):
    def sh(command_name, **fields):
        return command(process, command_name, **fields)

    source = HERE / args.game
    rules = json.loads((source / "tools.json").read_text())
    settings = json.loads((source / "world.json").read_text())
    settings.update(
        min_cell=[-128, -32, -128], size=[256, 64, 256], seed=221, surface="cubes", solid=True,
        streamed=True, stream_center=[-0.5, 2, 6.5], stream_radius=1, vertical_radius=1,
        max_pages=24, pages_per_tick=4, render_distance=32, distant_chunks=0,
        visual_lod=False, ticks=False, lighting=False, persistent=True, save_slot=args.game,
    )
    folder = create(sh, args, source / "assets")
    sh("set-plugin-resource", resource=f"{PLUGIN}/world", payload=settings)
    x = -1.5 if args.game == "builder" else -0.5
    actor = player(sh, folder, [x, 2.08, 6.5], args.camera)
    actions = tools(args.game, rules) + [
        ("Undo", "U", report(run("voxel_history", "undo"), "Undo")),
        ("Redo", "Y", report(run("voxel_history", "redo"), "Redo")),
        ("Explain result", "I", [{"type": "Say", "text": op("RecordField", "reason",
                               op("PluginRead", PLUGIN, "voxel_edit_info", 0))}]),
    ]
    for index, (name, key, body) in enumerate(actions):
        if key:
            sh("create-input-action", name=name)
            sh("add-input-binding", name=name, binding=key)
        add_script(sh, index, {"type": "WhenActionPressed", "action": name}, *body)
    finish(sh, folder, actor)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--game", choices=["builder", "quarry"], required=True)
    parser.add_argument("--name")
    parser.add_argument("--camera", choices=["third", "first"], default="third")
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    args = parser.parse_args()
    args.name = args.name or args.game.title()
    schema = args.package / "schemas/voxel.json"
    if not all(path.is_file() for path in (args.package / "plugin.json", args.package / "engine/Cargo.toml", schema)):
        parser.error("Missing sealed VOXEL package: point --package at the installed adapter folder")
    blocks = {b["type_id"] for b in json.loads(schema.read_text())["blocks"]}
    missing = {"voxel_surface", "voxel_history", "voxel_surface_rule", "voxel_edit_info"} - blocks
    if missing:
        parser.error(f"Missing {', '.join(sorted(missing))}: use a stock package with surface rules")
    with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        make(process, args)


if __name__ == "__main__":
    main()

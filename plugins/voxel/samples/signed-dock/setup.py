#!/usr/bin/env python3
"""Create a new signed-coordinate test project from a sealed VOXEL package."""

import argparse
import copy
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import uuid

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from stock_project import PLUGIN, add_script, command, create, finish, op, player, run, slot, stroke


def lamp(cell):
    return (
        {"op": "place", "cell": cell, "material": "stone"},
        {"op": "chip", "cell": cell, "region": [[1, 2, 1], [7, 8, 7]]},
        {"op": "embed", "cell": cell, "region": [[3, 2, 3], [5, 8, 5]], "material": "lamp"},
        {"op": "pour", "cell": cell, "sub": [1, 2, 1], "material": "water", "amount": 96},
    )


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


def stamp_actions(sh, arch):
    sh("create-variable", name="Plan", scope="actor")
    plan = {"kind": "Var", "name": "Plan"}
    details = op("PluginRead", PLUGIN, "voxel_stamp_info", plan)
    summary = {"type": "Say", "text": op("RecordField", "summary", details)}

    def preview(source, mode):
        value = op("PluginRead", PLUGIN, "voxel_preview_stamp", source, -1, 1, 0, 1, mode)
        return [{"type": "SetVariable", "name": "Plan", "value": value},
                run("voxel_show_stamp", plan), summary]

    capture = op("PluginRead", PLUGIN, "voxel_capture_stamp", json.dumps(arch["selection"]))
    asset = "assets/stamps/arch.blockstamp"
    return [
        ("Check blocked arch", "B", preview(asset, "strict")),
        ("Preview live arch", "Q", preview(capture, "replace")),
        ("Preview saved arch", "X", preview(asset, "replace")),
        ("Place arch", "P", [run("voxel_place_stamp", plan)]),
        ("Hide outline", "H", [run("voxel_show_stamp", "")]),
        ("Add obstruction", "K", [stroke({"op": "place", "cell": [-1, 3, 0], "material": "stone"})]),
        ("Undo stroke", "U", [run("voxel_history", "undo")]),
        ("Redo stroke", "Y", [run("voxel_history", "redo")]),
    ]


def gate_actions(sh):
    sh("create-variable", name="Plan", scope="actor")
    plan = {"kind": "Var", "name": "Plan"}
    preview = op("PluginRead", PLUGIN, "voxel_preview_stamp",
                 "assets/stamps/gate.blockstamp", 5, 1, -4, 1, "replace")
    return [
        ("Preview right gate", "X", [
            {"type": "SetVariable", "name": "Plan", "value": preview},
            run("voxel_show_stamp", plan),
        ]),
        ("Place right gate", "P", [run("voxel_place_stamp", plan)]),
        ("Hide preview", "H", [run("voxel_show_stamp", "")]),
        ("Cut left gate", "K", [stroke({"op": "remove", "cell": [-3, 4, -4]})]),
        ("Undo stroke", "U", [run("voxel_history", "undo")]),
        ("Redo stroke", "Y", [run("voxel_history", "redo")]),
        ("Fly out and return", "F", flight(False, 2.5)),
    ]


def support_actions(spawn):
    tests = [
        ("Cut another tile", "K", -24, 6),
        ("Cut this tile", "L", -7, 6),
        ("Cut across the section", "J", 6, 6),
        ("Cut at the seam", "I", 0, -2),
        ("Cut underfoot", "H", -1, 6),
    ]
    cuts = [(name, key, [stroke({"op": "remove", "cell": [x, 4, z]})])
            for name, key, x, z in tests]
    # Leave room for forward momentum past the eight immediate neighbours.
    clear = [{"op": "remove", "cell": [x, 4, z]} for x in (-2, -1, 0) for z in range(8)
             if (x, z) != (-1, 6)]
    return cuts + [
        ("Isolate the floor block", "X", [stroke(*clear)]),
        ("Cut while moving", "up arrow", [
            {"type": "Wait", "duration": slot(0.05)},
            stroke({"op": "remove", "cell": [-1, 4, 6]}),
        ]),
        ("Return to start", "R", [{"type": "GoTo", **dict(zip("xyz", map(slot, spawn)))}]),
        ("Undo stroke", "U", [run("voxel_history", "undo")]),
        ("Redo stroke", "Y", [run("voxel_history", "redo")]),
    ]


def display_actions(sh, script):
    sh("create-variable", name="Target", scope="actor")
    aim = op("PluginRead", PLUGIN, "voxel_display_surface", -0.5, 2.125, 4.5, 0, 0, -1, 8,
             op("False"))
    # Query each frame to keep the renderer's upload receipt active.
    watch = {"type": "SetVariable", "name": "Target", "value": aim}
    script(7, {"type": "WhenStarted"},
           {"type": "Forever", "body": [{"id": uuid.uuid4().hex, "kind": watch}]})
    target = {"kind": "Var", "name": "Target"}
    details = op("PluginRead", PLUGIN, "voxel_surface_info", target)

    def status(back):
        return op("RecordField", "status", op("PluginRead", PLUGIN, "voxel_edit_info", back))

    return [
        ("Test two picks", "K", [
            run("voxel_surface_edit", "remove", target, "stone"),
            run("voxel_surface_edit", "remove", target, "stone"),
            {"type": "Wait", "duration": slot(0.01)},
            {"type": "Say", "text": op("Join", status(1), op("Join", " / ", status(0)))},
        ]),
        ("Inspect surface", "I", [
            {"type": "Say", "text": op("RecordField", "status", details)},
        ]),
        ("Undo stroke", "U", [run("voxel_history", "undo")]),
        ("Redo stroke", "Y", [run("voxel_history", "redo")]),
    ]


def lift_actions(suffix=""):
    def read(name, *args):
        return op("PluginRead", PLUGIN, name, *args)

    def body(*steps):
        return [{"id": uuid.uuid4().hex, "kind": step} for step in steps]

    def wait(seconds):
        return {"type": "Wait", "duration": slot(seconds)}

    def drive(mode, target):
        return run("drive_voxel_joint", hinge, mode, target, 2000000, 100, 1000000, op("True"))

    def pilot(name, key, speed):
        pulse = run("drive_voxel_pilot", "velocity", speed)
        loop = {"type": "While", "condition": op("ActionDown", name + suffix),
                "body": body(pulse, wait(0.033))}
        return name, key, [loop]

    chassis = read("voxel_assembly_id", "chassis")
    deck = read("voxel_assembly_id", "deck")
    hinge = read("voxel_joint_id", "lift")
    build = [
        run("assemble_voxels", -4, 2, -4, -1, 2, -1, "chassis", "kinematic"),
        run("assemble_voxels", 0, 2, -4, 3, 2, -1, "deck", "kinematic"),
        wait(0.1),
        run("set_voxel_assembly_authority", deck, "dynamic"),
        run("voxel_face_socket", chassis, "base", "east", 3, 0, 2, 0, 0, 1),
        run("voxel_face_socket", deck, "pin", "west", 0, 0, 2, 0, 0, 1),
        run("join_voxel_assembly", deck, "pin", chassis, "base", "lift", "hinge", 0, 45),
        wait(0.1),
        drive("velocity", 0),
        run("add_voxel_assembly_seat", deck, "driver", 1, 0, 3, hinge, 36, 0, 0.1, 2.5),
    ]
    return [
        ("Build lift", "G", [{"type": "If", "condition": op("Eq", deck, 0), "body": body(*build)}]),
        ("Raise lift", "R", [drive("velocity", 36)]),
        ("Lower lift", "L", [drive("velocity", -36)]),
        ("Brake lift", "H", [drive("velocity", 0)]),
        ("Clear overhead stop", "K", [stroke({"op": "remove", "cell": [3, 4, -3]})]),
        ("Edit lift boards", "T", [run("edit_voxel_assembly", deck, 0, 0, 0, "corner[facing=south]")]),
        ("Check bearing", "B", [run("edit_voxel_assembly", deck, 0, 0, 2, "air")]),
        ("Sit on lift", "P", [run("mount_voxel_pilot", deck, "driver")]),
        ("Leave lift", "O", [run("dismount_voxel_pilot")]),
        pilot("Pilot up", "I", 36),
        pilot("Pilot down", "J", -36),
        ("Check pilot", "M", [{"type": "Say", "text": read("voxel_pilot_status")}]),
        ("Undo stroke", "U", [run("voxel_history", "undo")]),
        ("Redo stroke", "Y", [run("voxel_history", "redo")]),
    ]


def scanner():
    def field(key, record):
        return op("RecordField", key, record)

    def when(condition, *body):
        return {"type": "If", "condition": condition,
                "body": [{"id": uuid.uuid4().hex, "kind": step} for step in body]}

    marker = op("PluginRead", PLUGIN, "inspect_block_entity", -3, 1, 1)
    locker = op("PluginRead", PLUGIN, "inspect_block_entity", 1, 1, 1)
    data = field("data", locker)
    scan = [
        when(op("Eq", field("kind", marker), "sign"), run("set_voxel", -3, 2, 1, "glow")),
        when(op("RecordHasField", "label", data),
             when(op("Eq", field("label", data), "Pier"),
                  run("set_voxel", 1, 2, 1, "glow")),
             {"type": "Say", "text": op("Join", field("label", data),
                                        op("Join", " holds ", field("contents", locker)))}),
    ]
    return [
        ("Scan marker and locker", "Q", scan),
        ("Label and stock locker", "X", [run("set_block_data", "label", 1, 1, 1, "Pier"),
                                          run("add_items", 6, "rope", 1, 1, 1)]),
        ("Clear scanner lights", "Z", [run("set_voxel", x, 2, 1, "air") for x in (-3, 1)]),
    ]


def inlay_views():
    def enable(kind, active):
        return {"type": kind, "property": "Enabled", "value": slot(int(active))}

    def view(pitch, x, y, z, duration=0.4):
        return [{"type": "SetCameraPitch", "degrees": slot(pitch)},
                {"type": "Glide", **dict(zip(("seconds", "x", "y", "z"), map(slot, [duration, x, y, z])))}]

    pause = [enable("SetMotor", False), enable("SetController", False)]
    home = [*view(0, -0.5, 2.08, 6.5), enable("SetController", True), enable("SetMotor", True)]
    close = [*pause, *view(-80, -0.25, 3.6, 4.8)]
    zoom = [*pause, *view(-80, -0.5, 2.82, 4.77)]
    rake = [*pause, *view(-16, -0.25, 2.3, 7.8)]
    retreat = [*rake, {"type": "Wait", "duration": slot(1)},
               *view(-16, -0.25, 5.8, 21, 4), {"type": "Wait", "duration": slot(1)},
               *view(-16, -0.25, 2.3, 7.8, 4), *home]
    return [("Inspect caps", "C", close), ("Zoom into caps", "Z", zoom),
            ("Inspect slope", "V", rake),
            ("Fly back", "F", retreat), ("Return to dock", "B", home)]


def flight(vertical, home=-0.5):
    def enable(kind, active):
        return {"type": kind, "property": "Enabled", "value": slot(int(active))}

    def pitch(degrees):
        return {"type": "SetCameraPitch", "degrees": slot(degrees)}

    def glide(seconds, x, y, z):
        return {"type": "Glide", **dict(zip(("seconds", "x", "y", "z"), map(slot, [seconds, x, y, z])))}

    def wait(seconds):
        return {"type": "Wait", "duration": slot(seconds)}

    legs = ([pitch(-83), glide(4, -0.5, 121, 6.5), wait(1), glide(4, -0.5, 10, 6.5)]
            if vertical else
            [pitch(-7), glide(4, -0.5, 18, 112), wait(1), glide(3, 47.5, 11, 48),
             wait(1), glide(3, -0.5, 18, 112), wait(1), glide(4, -0.5, 4, 10)])
    return [enable("SetMotor", False), enable("SetController", False), *legs,
            pitch(0), glide(0.5, home, 2.08, 6.5), wait(0.5),
            enable("SetController", True), enable("SetMotor", True)]


def add_courier(sh, script):
    gold = "#F4AB30"
    made = sh("add-actor", shape="Cuboid", name="Courier")
    actor = made["id"] if isinstance(made, dict) else made
    sh("set-actor-visual", actorId=actor,
       visual={"shape": "Cuboid", "size": [0.8, 1, 0.8], "color": gold})
    sh("set-actor-placement", actorId=actor, placement={"position": [-5.5, 3.5, -4.5]})
    sh("create-input-action", name="Send courier")
    sh("add-input-binding", name="Send courier", binding="H")
    sh("select-actor", actorId=actor)
    step = {"type": "NavigateTo", "x": slot(5.5), "y": slot(3.5),
            "z": slot(-4.5), "speed": slot(2)}
    script(0, {"type": "WhenActionPressed", "action": "Send courier"},
           {"type": "GoTo", "x": slot(-5.5), "y": slot(3.5), "z": slot(-4.5)},
           {"type": "Forever", "body": [{"id": uuid.uuid4().hex, "kind": step}]})
    script(2, {"type": "WhenPlugin", "plugin": PLUGIN,
               "block": "when_voxel_regions", "event": "voxel_regions"},
           {"type": "SetColor", "color": slot("#2EC9B5")},
           {"type": "Wait", "duration": slot(0.8)},
           {"type": "SetColor", "color": slot(gold)})


PILOT_CONTROLS = {
    "Sit on lift": "north", "Leave lift": "rightthumb",
    "Pilot up": "righttrigger2", "Pilot down": "lefttrigger2",
}
CREW_CONTROLS = {"Build lift": "select", "Clear overhead stop": "lefttrigger",
                 "Edit lift boards": "righttrigger"}


def guest(walker, seat, spawn, color, bindings, controls, column):
    player = copy.deepcopy(walker)
    player["id"] = uuid.uuid4().hex
    player["name"] = f"Walker {seat + 1}"
    player["components"] = [c for c in player["components"]
                            if c["component"] not in ("Camera", "PlayerCamera")]
    parts = {c["component"]: c for c in player["components"]}
    parts["Place"]["placement"]["position"] = spawn
    parts["Look"]["visual"]["color"] = color
    parts["Render"]["visible"] = False
    parts["CharacterController"]["controller"]["id"] = uuid.uuid4().hex
    parts["CharacterMotor"]["motor"].update(id=uuid.uuid4().hex, player=seat)

    def on(y, event, *steps, action=None):
        hat = {"type": event}
        if action:
            hat["action"] = action
        elif event != "WhenStarted":
            hat["player"] = str(seat + 1)
        return {"id": uuid.uuid4().hex, "x": 0, "y": y,
                "instructions": [{"id": uuid.uuid4().hex, "kind": k} for k in (hat, *steps)]}

    def enable(kind, active):
        return {"type": kind, "property": "Enabled", "value": slot(int(active))}

    # Keep the authored motor assigned to the guest camera. Disable idle seats during Play.
    player["strands"] = [
        on(0, "WhenStarted", enable("SetMotor", False), enable("SetController", False)),
        on(300, "WhenPlayerJoins", {"type": "GoTo", **dict(zip("xyz", map(slot, spawn)))},
           enable("SetController", True), enable("SetMotor", True),
           {"type": "SetVisible", "visible": True}),
        on(740, "WhenPlayerLeaves", enable("SetMotor", False), enable("SetController", False),
           {"type": "SetVisible", "visible": False}),
    ]
    if bindings:
        suffix = f" P{seat + 1}"
        for name, _, steps in bindings(suffix):
            if name in controls:
                x = column(name) if column else 0
                item = on(0 if x else 400 * len(player["strands"]), "WhenActionPressed",
                          *steps, action=name + suffix)
                item["x"] = x
                player["strands"].append(item)
    return player


def set_players(folder, actor, args):
    # The shell doesn't expose player copies of input actions. Edit only this new, closed project.
    file = folder / "project.blockloom"
    project = json.loads(file.read_text())
    actions = project["settings"]["input"]["actions"]
    pilot, crew, bindings, column = {}, {}, None, None
    spawns = [[-2.5, 2.08, 6.5], [1.5, 2.08, 6.5]]
    if args.lift:
        pilot, crew, bindings = PILOT_CONTROLS, CREW_CONTROLS, lift_actions
        spawns = [[0.25, 2.08, 3.5], [2.75, 2.08, 3.5]]
    if args.stepper:
        import stepper
        pilot, crew = stepper.PILOT_CONTROLS, stepper.CREW_CONTROLS
        bindings, column = stepper.bindings, stepper.column
        spawns = [[3.5, 8.08, 4.5], [7.5, 8.08, 4.5]]
    controls = {**pilot, **crew}
    for action in actions:
        if controls and action["name"] == "Fire":
            # Reserve the right shoulder for workshop edits. Keep the mouse action.
            action["bindings"] = [b for b in action["bindings"]
                                  if b.get("button") != "righttrigger"]
        if action["name"] in controls:
            action["bindings"].append({"binding": "GamepadButton", "button": controls[action["name"]]})
    if not args.lan:
        file.write_text(json.dumps(project, indent=2) + "\n")
        return
    gameplay = [a for a in actions if (a.get("map") == "Gameplay" or a["name"] == "Jump"
                                       or a["name"] in controls)
                and not a.get("player")]
    for seat in (1, 2):
        for base in gameplay:
            if seat == 2 and base["name"] in crew:
                continue
            action = copy.deepcopy(base)
            action.update(name=f"{base['name']} P{seat + 1}", player=seat)
            for buttons in [action["bindings"], *action.get("composite", {}).values()]:
                buttons[:] = [b for b in buttons if b["binding"].startswith("Gamepad")]
            actions.append(action)
    if not any(a["name"] == "Interact P3" for a in actions):
        raise RuntimeError("Missing Interact action: create the sample with a player preset")
    for scene in (folder / "assets/scenes").glob("*.blockscene"):
        data = json.loads(scene.read_text())
        walker = next((a for a in data["actors"] if a["id"] == actor), None)
        if walker:
            data["actors"].extend([
                guest(walker, 1, spawns[0], "#5089E0", bindings, controls, column),
                guest(walker, 2, spawns[1], "#EF8835", bindings, pilot, column),
            ])
            scene.write_text(json.dumps(data, indent=2) + "\n")
            file.write_text(json.dumps(project, indent=2) + "\n")
            return
    raise RuntimeError("Missing Walker: regenerate the signed dock")


def make(process, args):
    def sh(name_, **fields):
        return command(process, name_, **fields)

    folder = create(sh, args, None if args.control else HERE / "assets")
    settings = {
        "min_cell": [-128, 0, -128], "size": [256, 32, 256],
        "seed": 221, "preset": "empty", "surface": "cubes", "solid": True,
        "voxel_size": 1, "streamed": True, "stream_radius": 1, "vertical_radius": 0,
        "max_pages": 12, "pages_per_tick": 4, "stream_center": [-0.5, 2, 6.5],
        "render_distance": 32, "distant_chunks": args.far, "visual_lod": args.far > 0,
        "lighting": False, "ticks": False, "persistent": True, "save_slot": "dock",
        "edits": [] if args.grove or args.gates or args.markers or args.stamps else terrain(args.control),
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
    if args.grove or args.gates:
        graph = "gate.blockgen" if args.gates else "grove.blockgen"
        world = folder / "assets/worlds" / graph
        world.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(HERE / graph, world)
        settings.update(preset="graph", worldgen_file=f"assets/worlds/{graph}",
                        min_cell=[-128, -32, -128], size=[256, 64, 256], vertical_radius=1,
                        max_pages=24, seed=args.seed, save_slot="grove")
        if args.gates:
            asset = folder / "assets/stamps/gate.blockstamp"
            asset.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(HERE / asset.name, asset)
            settings.update(save_slot="gates", stream_center=[2.5, 2, 6.5])
    if args.stamps:
        arch = json.loads((HERE / "arch.json").read_text())
        asset = folder / "assets/stamps/arch.blockstamp"
        asset.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(HERE / "arch.blockstamp", asset)
        settings.update(edits=arch["edits"], save_slot="arch")
    if args.scanner:
        settings["blocks"].extend([
            json.dumps({"name": "marker", "id": 50, "color": "#20978E",
                        "entity": {"kind": "sign", "slots": 0}}),
            json.dumps({"name": "locker", "id": 51, "color": "#D76424",
                        "entity": {"kind": "chest", "slots": 2, "stack": 4}}),
        ])
        settings["edits"].extend(["set -3 1 1 marker", "set 1 1 1 locker"])
    if args.markers:
        settings["blocks"].extend([
            json.dumps({"name": "pinkblock", "id": 52, "color": "#fa0073"}),
            json.dumps({"name": "blueblock", "id": 53, "color": "#2266ff"}),
        ])
        marks = [f"set {x * 32 + 31} 31 {z * 32 + 31} stone"
                 for x in range(-16, 16) for z in range(-8, 8)]
        settings.update(size=[1024, 64, 512], min_cell=[-512, -32, -256], seed=7,
                        edits=marks + ["fill -4 0 -4 4 0 10 wood", "set -1 2 3 pinkblock"],
                        save_slot="markers")
    if args.lan:
        sh("set-multiplayer", settings={"enabled": True, "max_guests": 2, "announce": False})
        settings["max_pages"] = 36
    if args.survey and not args.grove:
        settings["size"][1] = 160
    if args.bridge:
        settings["edits"].extend([
            "fill -7 0 -7 7 1 -4 air",
            "fill -7 0 -6 -6 2 -4 stone",
            "fill 6 0 -6 7 2 -4 stone",
            "fill -6 2 -5 6 2 -5 wood",
        ])
    if args.lighting:
        settings.update(lighting=True, daylight=0.2)
        settings["edits"].append("fill -4 0 0 3 0 5 stone")
    if args.simulation is not None:
        settings["simulation_chunks"] = args.simulation
    if args.detail is not None:
        settings["detail_chunks"] = args.detail
    if args.member_pixels is not None:
        settings["member_pixels"] = args.member_pixels
    if args.inlay:
        from inlay import build
        inserts = build(folder, settings, args.chart == "array", args.inlay, args.bake_size or 288)
    elif args.chart:
        from chart import wall
        inserts = wall(folder, settings, args.chart == "array", args.variation)
    if args.support:
        settings.update(persistent=False, stream_center=[-0.5, 6, 6.5], edits=[
            "fill -26 0 -8 15 0 9 grass",
            "fill -26 4 -8 15 4 9 wood",
            "fill -3 5 -6 1 9 -6 stone",
            "fill -3 8 -5 1 8 -2 stone",
        ])
    if args.display:
        settings.update(save_slot="display", edits=[
            "fill -10 0 -8 9 0 8 grass",
            "fill -3 1 -1 1 1 0 wood",
            "set -1 2 0 corner[facing=east]",
            "set -1 2 -1 roof[facing=west]",
        ])
    if args.lift:
        settings.update(save_slot="crew" if args.lan else "lift", edits=[
            "fill -16 0 -16 15 0 15 grass",
            "fill -6 0 -6 5 0 7 wood",
            "fill -4 2 -4 -1 2 -1 stone",
            "fill 0 2 -4 3 2 -1 wood",
            "fill -4 1 -4 -4 1 -1 stone",
            "fill 5 1 -3 5 4 -3 stone",
            "set 4 4 -3 stone",
            "set 3 4 -3 glow",
            "set -3 1 1 roof[facing=south]",
            "set -3 1 2 wood",
        ])
    if args.stepper:
        import stepper
        settings.update(stepper.floor())
    sh("set-plugin-resource", resource=f"{PLUGIN}/world", payload=settings)
    spawn = [1.5, 2.08, 4.5] if args.lift else [-0.5, 2.08, 6.5]
    if args.stepper:
        # Leave the driver's anchor and exit clear for a guest.
        spawn = [5.5, 8.08, 3.45 if args.lan else 4.5]
    if args.gates:
        spawn[0] = 2.5
    if args.support:
        spawn[1] = 6.08
    actor = player(sh, folder, spawn, args.camera)
    if args.stepper and args.camera == "third":
        sh("set-actor-component", actorId=actor, name="Camera", component={
            "component": "Camera", "camera": {"view": "ThirdPerson", "offset": [0, 0.15, 0],
                                               "distance": 12, "pitch": 22, "fov": 82}})
    if args.inlay and args.camera == "first":
        # Keep the inspection camera's own shadow off the inlay.
        sh("set-actor-visible", actorId=actor, visible=False)

    def script(i, hat, *body):
        add_script(sh, i, hat, *body)

    def strand(i, action, *body):
        x = stepper.column(action) if args.stepper else 0
        add_script(sh, 0 if x else i, {"type": "WhenActionPressed", "action": action}, *body, x=x)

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
    if args.grove:
        bindings = [
            ("Edit gate", "L", [stroke({"op": "remove", "cell": [0, 7, -7]})]),
            ("Clear tree and dig", "P", [stroke(
                {"op": "box", "cell": [-10, -1, -11], "end": [-6, 8, -7], "material": "air"})]),
            ("Undo stroke", "U", [run("voxel_history", "undo")]),
            ("Redo stroke", "Y", [run("voxel_history", "redo")]),
            ("Survey the coast", "F", flight(False)),
            ("Look down from above", "V", flight(True)),
        ]
    elif args.survey:
        bindings.extend([
            ("Survey the coast", "F", flight(False)),
            ("Look down from above", "V", flight(True)),
            ("Clear tree and dig", "P", [stroke(
                {"op": "box", "cell": [-10, 1, -11], "end": [-6, 7, -7], "material": "air"},
                {"op": "box", "cell": [-10, 0, -11], "end": [-6, 0, -7], "material": "air"})]),
        ])
    if args.chart:
        bindings = [("Cut and insert", "H", [stroke(*inserts)]),
                    ("Undo stroke", "U", [run("voxel_history", "undo")]),
                    ("Redo stroke", "Y", [run("voxel_history", "redo")])]
        if args.inlay:
            bindings.extend(inlay_views())
    if args.bridge:
        bindings = [entry for entry in bindings if entry[1] != "K"]
        bindings.append(("Cut bridge", "K", [stroke({"op": "remove", "cell": [0, 2, -5]})]))
    if args.lighting:
        bindings.append(("Light the seam", "I", [stroke(*lamp([-1, 1, 2]))]))
    if args.scanner:
        bindings.extend(scanner())
    if args.markers:
        bindings = [
            ("Show blue", "Q", [run("set_voxel", -1, 2, 3, "blueblock")]),
            ("Show pink", "X", [run("set_voxel", -1, 2, 3, "pinkblock")]),
        ]
    if args.stamps:
        bindings = stamp_actions(sh, arch)
    if args.gates:
        bindings = gate_actions(sh)
    if args.lift:
        bindings = lift_actions()
    if args.stepper:
        bindings = stepper.actions(sh)
    if args.display:
        bindings = display_actions(sh, script)
    if args.support:
        bindings = support_actions(spawn)
    for index, (name, key, steps) in enumerate(bindings, 2):
        sh("create-input-action", name=name)
        sh("add-input-binding", name=name, binding=key)
        strand(index, name, *steps)
    if args.bridge:
        add_courier(sh, script)
        sh("select-actor", actorId=actor)
    if args.lan or args.stepper:
        sh("save-project")
        sh("close-project")
        set_players(folder, actor, args)
        sh("open-project", path=str(folder))
        sh("select-actor", actorId=actor)
    if args.lan and not args.stepper:
        # Two seats can ask for one slot. Only the winning stroke lights its marker.
        for seat, shape, side in [(2, "corner[facing=west]", -1), (3, "roof[facing=east]", 1)]:
            strand(len(bindings) + seat, f"Interact P{seat}",
                   stroke({"op": "place", "cell": [0, 1, 1], "material": shape},
                          {"op": "place", "cell": [side, 1, 1], "material": "glow"}))
    finish(sh, folder, actor)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    parser.add_argument("--name", default="Signed dock")
    parser.add_argument("--control", action="store_true", help="Use only legacy stock shapes")
    parser.add_argument("--grove", action="store_true", help="Generate a grove and gates from an editable terrain graph")
    parser.add_argument("--gates", action="store_true", help="Compare a generated gate with a manual stamp")
    parser.add_argument("--seed", type=int, help="Set the graph seed (default 7)")
    parser.add_argument("--lan", action="store_true", help="Add two guest seats and a shared placement")
    parser.add_argument("--survey", action="store_true", help="Fly across signed sections and return to the dock")
    parser.add_argument("--bridge", action="store_true", help="Send a courier across an editable bridge")
    parser.add_argument("--lighting", action="store_true", help="Test an embedded lamp across a seam at dusk")
    parser.add_argument("--scanner", action="store_true", help="Inspect a marker and a locker without creating records")
    parser.add_argument("--markers", action="store_true", help="Time a visible edit with 512 saved sections")
    parser.add_argument("--stamps", action="store_true", help="Preview and place a rotated arch across a seam")
    parser.add_argument("--lift", action="store_true", help="Build and ride a powered dockside lift")
    parser.add_argument("--stepper", action="store_true", help="Pilot a five-body walker on two sliding feet")
    parser.add_argument("--display", action="store_true", help="Check collider and upload receipts at a seam")
    parser.add_argument("--support", action="store_true", help="Compare the camera and capsule during cuts")
    parser.add_argument("--chart", choices=["array", "tile"], help="Compare repeating texture paths on a test wall")
    parser.add_argument("--inlay", choices=["triangle", "square"], help="Compare baked basalt posts and stone panels")
    parser.add_argument("--bake-size", type=int, help="Inlay PNG side in pixels (default 288)")
    parser.add_argument("--variation", action="store_true", help="Mark the wall with seeded colors and turns")
    parser.add_argument("--ticks", action="store_true", help="Let water flow in the custom world")
    parser.add_argument("--camera", choices=["first", "third"], default="first")
    parser.add_argument("--far", type=int, choices=range(257), metavar="0..256", default=0)
    parser.add_argument("--simulation", type=int, choices=range(65), metavar="0..64")
    parser.add_argument("--detail", type=int, choices=range(65), metavar="0..64")
    parser.add_argument("--member-pixels", type=int, choices=range(257), metavar="0..256")
    args = parser.parse_args()
    if args.stepper and any((args.control, args.grove, args.gates, args.chart, args.bridge,
                             args.lighting, args.scanner, args.markers, args.lift, args.display, args.survey,
                             args.support, args.stamps, args.ticks, args.far, args.simulation is not None,
                             args.detail is not None, args.member_pixels is not None)):
        parser.error("Stepper uses its own workshop: combine --stepper only with --camera and --lan")
    if args.support and any((args.control, args.grove, args.gates, args.chart, args.lan, args.bridge,
                             args.lighting, args.scanner, args.survey, args.ticks, args.markers,
                             args.stamps, args.lift, args.display)):
        parser.error("The floor test needs its own project: omit other fixture modes")
    if args.display and any((args.control, args.grove, args.gates, args.chart, args.lan, args.bridge,
                             args.lighting, args.scanner, args.survey, args.ticks, args.markers,
                             args.stamps, args.lift)):
        parser.error("The display test needs its own project: omit other fixture modes")
    if args.gates and any((args.control, args.grove, args.chart, args.lan, args.bridge, args.lighting,
                           args.scanner, args.survey, args.ticks, args.markers, args.stamps, args.lift)):
        parser.error("Generated gates need their own project: omit other fixture modes")
    if args.lift and any((args.control, args.grove, args.chart, args.bridge, args.lighting,
                          args.scanner, args.survey, args.ticks, args.markers, args.stamps)):
        parser.error("The lift needs its own project: omit other fixture modes")
    if args.stamps and any((args.control, args.grove, args.chart, args.lan, args.bridge, args.lighting,
                            args.scanner, args.survey, args.ticks, args.markers)):
        parser.error("The arch needs its own project: omit other fixture modes")
    if args.markers and any((args.control, args.grove, args.chart, args.lan, args.bridge, args.lighting,
                             args.scanner, args.survey, args.ticks)):
        parser.error("The save test needs its own project: omit other fixture modes")
    if args.grove and (args.control or args.chart or args.lan or args.bridge or args.lighting or args.scanner):
        parser.error("Grove needs its own project: omit other fixture modes")
    if args.seed is not None and (not (args.grove or args.gates) or not -(2**31) <= args.seed < 2**31):
        parser.error("Invalid seed: use --grove or --gates and a signed 32-bit integer")
    if args.seed is None:
        args.seed = 7
    if args.lan and args.control:
        parser.error("The LAN placement uses authored shapes: omit --control")
    if args.bridge and args.control:
        parser.error("The bridge uses stroke history: omit --control")
    if args.lighting and (args.control or args.chart):
        parser.error("The lamp uses the custom dock: omit --control and --chart")
    if args.scanner and (args.control or args.chart or args.lan):
        parser.error("The locker needs a free dock cell: omit --control, --chart and --lan")
    if args.chart and (args.control or args.lan or args.survey or args.bridge):
        parser.error("The test wall replaces the dock: omit --control, --lan, --survey and --bridge")
    if args.variation and not args.chart:
        parser.error("Missing test wall: choose --chart array or --chart tile")
    if args.inlay and (not args.chart or args.variation):
        parser.error("Inlays use fixed artwork: choose --chart array or --chart tile and omit --variation")
    if args.bake_size is not None and (not args.inlay or not 16 <= args.bake_size <= 512):
        parser.error("Invalid bake size: choose --inlay and use 16 to 512 pixels")
    if not (args.package / "plugin.json").is_file():
        parser.error("Missing sealed VOXEL package: point --package at the folder containing plugin.json")
    with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        make(process, args)


if __name__ == "__main__":
    main()

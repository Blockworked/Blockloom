"""Make an editable single-player lift with stock VOXEL blocks."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import uuid

SAMPLES = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SAMPLES))
from stock_project import PLUGIN, add_script, create, op, run, slot, stroke


def construct(sh, args):
    folder = create(sh, args, None)
    settings = {
        "min_cell": [0, 0, 0], "size": [32, 16, 32], "origin": [0, 0.5, 0],
        "seed": 221, "preset": "empty", "surface": "cubes", "solid": True,
        "voxel_size": 1, "streamed": False, "persistent": False,
        "lighting": False, "ticks": False, "gpu_meshing": False,
        "edits": [
            "fill 4 5 8 7 5 11 stone", "fill 20 5 8 23 5 11 wood",
            "set 23 7 10 glow",
        ],
    }
    sh("set-plugin-resource", resource=f"{PLUGIN}/world", payload=settings)
    sh("set-gravity", gravity=[0, 0, 0])
    for actor in sh("get-state")["project"]["actors"]:
        sh("remove-actor", actorId=actor["id"])
    sh("set-camera", camera={"position": [14, 11, 32], "look_at": [14, 6.5, 10]})

    def blank(name, at):
        result = sh("add-actor", shape="Cuboid", name=name)
        actor = result["id"] if isinstance(result, dict) else result
        sh("set-actor-visible", actorId=actor, visible=False)
        sh("set-actor-placement", actorId=actor, placement={"position": at})
        return actor

    def room(name, x):
        actor = blank(name, [x, 6, 10.5])
        sh("add-actor-component", actorId=actor, component={"component": "Room", "room": {
            "size": [8, 8], "depth": 8, "camera": False}})
        return actor

    base = room("Workshop", 4)
    far = room("Loft", 24)
    angle = math.radians(37)
    cs, sn = math.cos(angle), math.sin(angle)
    sh("save-project")
    state = sh("select-actor", actorId=base)
    host = next(a for a in state["project"]["actors"] if a["id"] == base)
    component = next(c for c in host["components"] if c["component"] == "Room")
    spec = {"version": 1, "rotation": [0, 37, 0], "to_rotation": [0, 0, 0]}
    if not args.static:
        spec["motion"] = {"period": 2, "velocity": [sn * 0.22, 0, cs * 0.22],
                          "to_velocity": [0, 0, 0.22], "to_angular_velocity": [0, 0, 3]}
    component["room"]["doorway_3d"] = {"to": far, "face": "Right", "to_face": "Left",
                                       "size": [6, 6], "continuous": spec}
    sh("set-actor-component", actorId=base, name="Room", component=component,
       portalRevision=state["portal_revision"])
    workshop(sh, blank, args.static)
    control = blank("Winch", [6, 4, 10])
    sh("select-actor", actorId=control)

    def read(name, label):
        return op("PluginRead", PLUGIN, name, label)

    def wait(duration):
        return {"type": "Wait", "duration": slot(duration)}

    def drive(speed):
        return run("drive_voxel_joint", hinge, "velocity", speed, 2000000, 100, 1000000, op("True"))

    chassis = read("voxel_assembly_id", "chassis")
    deck = read("voxel_assembly_id", "deck")
    hinge = read("voxel_joint_id", "lift")
    show_controls(sh)
    add_script(sh, 0, {"type": "WhenStarted"},
               run("assemble_voxels", 4, 5, 8, 7, 5, 11, "chassis", "kinematic"),
               run("assemble_voxels", 20, 5, 8, 23, 5, 11, "deck", "kinematic"),
               wait(0.1),
               run("place_voxel_assembly", chassis, 8 - 2 * cs - 0.5 * sn, 5.5, 10.5 + 2 * sn - 0.5 * cs, 37),
               wait(0.15),
               run("set_voxel_assembly_authority", deck, "dynamic"),
               run("voxel_face_socket", chassis, "base", "east", 3, 0, 2, 0, 0, 1),
               run("voxel_face_socket", deck, "pin", "west", 0, 0, 2, 0, 0, 1),
               run("join_voxel_assembly", deck, "pin", chassis, "base", "lift", "hinge", 0, 45),
               wait(0.1), drive(0))
    actions = [
        ("Raise deck", "R", drive(36)), ("Brake", "H", drive(0)),
        ("Release stop", "K", stroke({"op": "remove", "cell": [23, 7, 10]})),
        ("Lower deck", "L", drive(-36)),
    ]
    for i, (action, key, step) in enumerate(actions):
        sh("create-input-action", name=action)
        sh("add-input-binding", name=action, binding=key)
        add_script(sh, i, {"type": "WhenActionPressed", "action": action}, step, x=900)
    sh("save-project")
    sh("plugin-sync", offline=True)
    return folder


def body(*steps):
    return [{"id": uuid.uuid4().hex, "kind": step} for step in steps]


def variable(name):
    return {"kind": "Var", "name": name}


def store(name, value):
    return {"type": "SetVariable", "name": name, "value": value}


def track_frame(sh, actor, x, dx, dz, spin):
    # Sample the same two-second shuttle for the trim. The Room alone drives the hinge.
    sh("select-actor", actorId=actor)
    for name in ("Beat", "Travel"):
        sh("create-variable", name=name, scope="actor")
    beat, travel = variable("Beat"), variable("Travel")
    time = op("Mod", op("Add", op("Div", beat, 60), 0.5), 2)
    steps = [
        store("Beat", op("Mod", op("Add", beat, 1), 120)),
        store("Travel", op("Sub", 0.5, op("Math", "Abs", op("Sub", time, 1)))),
    ]
    for sign in (1, -1):
        distance = op("Mul", sign, travel)
        delta = op("Sub", 0.5, distance)
        tip = op("Sub", 0.375, op("Mul", 2, op("Mul", delta, delta)))
        steps.append({"type": "If", "condition": op("Gt", distance, 0.25),
                      "body": body(store("Travel", op("Mul", sign, tip)))})
    steps.append({"type": "GoTo", "x": op("Add", x, op("Mul", dx, travel)),
                  "y": slot(6), "z": op("Add", 10.5, op("Mul", dz, travel))})
    if spin:
        steps.append({"type": "SetRotation", "axis": "Z", "degrees": op("Mul", spin, travel)})
    add_script(sh, 0, {"type": "WhenStarted"}, {"type": "Forever", "body": body(*steps)})


def workshop(sh, blank, static):
    def block(name, at, size, color, rotation=None, parent=None):
        data = sh("add-actor", shape="Cuboid", name=name)
        actor = data["id"] if isinstance(data, dict) else data
        sh("set-actor-visual", actorId=actor, visual={"shape": "Cuboid", "color": color, "size": size})
        sh("set-actor-placement", actorId=actor, placement={"position": at, "rotation": rotation or [0, 0, 0]})
        if parent:
            sh("move-actor", actorId=actor, parent=parent)

    def gate(x, yaw, spin, color, label):
        hub = blank(label, [x, 6, 10.5])
        sn, cs = math.sin(math.radians(yaw)), math.cos(math.radians(yaw))
        for side in (-1, 1):
            p = [x + side * 3.09 * sn, 6, 10.5 + side * 3.09 * cs]
            block("Upright", p, [0.14, 6, 0.14], color, [0, yaw, 0], hub)
            block("Sill", [x, 6 + side * 3.09, 10.5], [0.24, 0.18, 6.35], color, [0, yaw, 0], hub)
        if not static:
            track_frame(sh, hub, x, 0.22 * sn, 0.22 * cs, spin)

    gate(8, 37, 0, "#48E6C7", "Workshop rim")
    gate(20, 0, 3, "#BEACFF", "Loft rim")
    block("Back wall", [14, 5.4, 5.6], [42, 20, 0.4], "#26384E")
    block("Pit", [14, 0.8, 10], [42, 0.3, 17], "#34465C")
    for x in (5.8, 22.3):
        block("Plinth", [x, 1.76, 10.5], [8, 1.6, 8], "#526A83")
        block("Skirting", [x, 2.35, 14.52], [7.96, 0.08, 0.08], "#9FB9D2")
    block("Pier", [6, 4, 11], [1.75, 2.95, 2.2], "#647992", [0, 37, 0])
    block("Roof", [23.5, 9.75, 10.5], [0.32, 2.5, 0.3], "#758EA8")
    for angle in range(0, 46, 5):
        r = math.radians(angle)
        major = angle % 15 == 0
        block("Angle scale", [20 + 5 * math.cos(r), 6 + 5 * math.sin(r), 7.4],
              [0.48 if major else 0.22, 0.06, 0.08],
              "#FAEDCB" if major else "#95A8C2", [0, 0, angle])


def show_controls(sh):
    def prop(name, which, value):
        return {"type": "SetUiProp", "prop": which, "element": slot(name), "value": slot(value)}

    def label(name, text, anchor):
        return [
            {"type": "ShowLabel", "element": slot(name), "text": slot(text), "anchor": anchor,
             "x": slot(0), "y": slot(20 if anchor == "Top" else -20), "width": slot(580),
             "height": slot(40), "parent": slot("")},
            prop(name, "Background", "#101725ec"), prop(name, "Padding", 12)]

    sh("create-variable", name="Bearing", scope="actor")
    readings = [store("Bearing", op("PluginRead", PLUGIN, "voxel_joint_state", "lift", "a"))]
    for name, key in (("Angle", "position"), ("Speed", "speed"), ("Torque", "torque"), ("Load", "force")):
        sh("create-variable", name=name, scope="global")
        readings.append(store(name, op("RecordField", key, variable("Bearing"))))
    caption = op("Join", "Hinge  ", op("Join", op("Round", variable("Angle")),
                 op("Join", " degrees    Bearing load  ", op("Join", op("Round", op("Div", variable("Load"), 1000)), " kN"))))
    readings.append(prop("Lift", "Text", caption))
    readings.append({"type": "Wait", "duration": slot(0.05)})
    add_script(sh, 0, {"type": "WhenStarted"},
               *label("Keys", "R  Raise    H  Brake    K  Remove stop    L  Lower", "Bottom"),
               *label("Lift", "Building the lift", "Top"),
               {"type": "Wait", "duration": slot(0.6)},
               {"type": "Forever", "body": body(*readings)}, x=1700)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--name", default="Portal lift")
    parser.add_argument("--shell", type=Path, required=True)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--static", action="store_true")
    parser.add_argument("--source-only", action="store_true")
    args = parser.parse_args()
    if (not args.name.strip() or Path(args.name).name != args.name or args.name in (".", "..")
            or args.name != args.name.strip()):
        parser.error("Invalid project name: use a single folder name")
    project = args.folder.resolve() / args.name
    if project.exists() or project.is_symlink():
        parser.error("Project already exists: choose another name or folder")
    if project.is_relative_to(args.package.resolve()):
        parser.error("Project is inside the adapter: choose a separate folder")
    output = project.with_name(args.name + " export")
    if not args.source_only and (output.exists() or output.is_symlink()):
        parser.error("Export folder exists: choose another name or folder")
    if not (args.package / "plugin.json").is_file() or not (args.package / "engine/src").is_dir():
        parser.error("Missing sealed package: pass the adapter folder containing plugin.json and engine/src")
    if not args.shell.is_file():
        parser.error("Missing shell: pass the path to blockloom-shell")
    env = dict(os.environ, BLOCKLOOM_PORTAL_LAB="1")
    with subprocess.Popen([args.shell], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env) as proc:
        def sh(cmd, **fields):
            proc.stdin.write(cmd + " " + json.dumps(fields) + "\n")
            proc.stdin.flush()
            while True:
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError(f"Shell closed during {cmd}: check the runtime log")
                if line.startswith("{"):
                    break
            response = json.loads(line)
            if not response["ok"]:
                raise RuntimeError(f"{cmd}: {response['error']}")
            if cmd in ("select-actor", "get-state"):
                return response["state"]
            return response["result"]
        try:
            folder = construct(sh, args)
            out = {"project": str(folder)}
            if not args.source_only:
                out["runtime"] = sh("build-project-runtime")
                out["build"] = sh("build-game", path=str(output))
            print(json.dumps(out))
        finally:
            sh("close-project")


if __name__ == "__main__":
    main()

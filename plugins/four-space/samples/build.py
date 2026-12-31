#!/usr/bin/env python3
"""Create editable samples with public shell and plugin commands only."""

import argparse
import json
import shutil
import subprocess
import sys
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from package import ID, PACKAGE, SHELL


@contextmanager
def editor():
    with subprocess.Popen(
        [SHELL, "--no-state"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as process:

        def call(cmd, **args):
            line = cmd + "".join(
                " " + k + "=" + json.dumps(v, separators=(",", ":")) for k, v in args.items()
            )
            process.stdin.write(line + "\n")
            process.stdin.flush()
            response = json.loads(process.stdout.readline())
            if not response["ok"]:
                raise RuntimeError(cmd + ": " + response["error"])
            return response["result"]

        try:
            yield call
        finally:
            process.stdin.close()


def blank(sh, base, name, camera=(0, 1.05, 6.8), *, install=True):
    sh("create-project", name=name, location=str(base), mode="ThreeD")
    folder = base / name
    sh("save-project")
    (path,) = (folder / "assets/scenes").glob("*.blockscene")
    for item in json.loads(path.read_text())["actors"]:
        sh("remove-actor", actorId=item["id"])
    sh("set-background", color="#111B2D")
    sh("set-camera", camera={"position": list(camera), "look_at": [0, 0, 0], "zoom": 1})
    sh(
        "set-lighting",
        lighting={"light_direction": [1, 1, 5], "illuminance": 8200, "ambient_brightness": 650},
    )
    made = sh("add-actor", name="Station", shape="Cuboid")
    actor = made["id"] if isinstance(made, dict) else made
    sh("remove-actor-component", actorId=actor, name="Look")
    sh("set-actor-placement", actorId=actor, placement={"position": [0, 0, 0]})
    sh("select-actor", actorId=actor)
    if not install:
        return folder, actor
    shutil.copytree(PACKAGE, folder / "plugins" / ID)
    version = json.loads((PACKAGE / "plugin.json").read_text())["version"]
    sh("plugin-install", id=ID, version="=" + version, source="path:plugins/" + ID, offline=True)
    sh(ID + "/attach", actor=actor)
    return folder, actor


def create(sh, base, name):
    sample = name == "Sections"
    second = name == "Passages"
    folder, actor = blank(sh, base, name, (0, 1.62, 7.3) if sample else (0, 1.05, 6.8))
    if name == "Blank":
        sh("save-project")
        sh("close-project")
        return folder
    if sample:
        sh("import-assets", parent="assets", paths=[str(HERE / "weave.png")])
        sh(
            "set-lighting",
            lighting={"light_direction": [-3, 5, 4], "illuminance": 9600, "ambient_brightness": 525},
        )
    for cmd, fields in json.loads((HERE / (name + ".json")).read_text()):
        sh(ID + "/" + cmd, **fields)
    if not sample:
        sh(ID + "/select", object="Key" if second else "Shaft")
        sh(ID + "/view", slice=-200 if second else 0, hints=False)
    actions = {
        "Slide left": "a",
        "Slide right": "d",
        "Lift W": "e",
        "Lower W": "q",
        "Follow": "f",
        "Reset": "r",
        "Grip": "g",
        "Center": "space",
    }
    if sample:
        actions = {
            "Next": "e",
            "Previous": "q",
            "Pause": "space",
            "Tilt": "t",
            "Untilt": "y",
            "Ghost": "g",
            "Reset": "r",
            "Align": "a",
            "Probe": "mouse:left",
        }
    elif second:
        actions.update({"Turn": "t", "Reverse": "y"})
    else:
        actions.update({"Compare": "c", "Raise": "w", "Drop": "s", "Back": "z", "Forward": "x"})
    for action, key in actions.items():
        sh("create-input-action", name=action)
        sh("add-input-binding", name=action, binding=key)
    # Set up the hand on the ordinary block canvas, including after a reset.
    triggers = ["Reset", "Align"] if sample else ["Start", "Reset"]
    if name == "Clamp":
        triggers.append("Compare")
    for row, action in enumerate(triggers):
        hat = (
            {"type": "WhenStarted"}
            if action == "Start"
            else {"type": "WhenActionPressed", "action": action}
        )
        strand = sh("add-strand", x=0, y=row * 180, instruction=hat)
        steps = [] if action == "Start" else [(action.lower(), [])]
        if not sample:
            steps.append(("grab", [{"kind": "Text", "value": "Handle" if second else "Grip"}]))
        for index, (op, args) in enumerate(steps, 1):
            sh(
                "add-instruction",
                strandId=strand["id"] if isinstance(strand, dict) else strand,
                path=[{"index": index, "slot": None}],
                instruction={"type": "PluginBlock", "plugin": ID, "block": op, "args": args},
            )
    sh("create-script", actorId=actor)
    sh("save-project")
    sh("close-project")
    (script,) = (folder / "assets/scripts").glob("*.rs")
    if sample:
        script.write_text((HERE / "sections.rs").read_text())
    else:
        script.write_text(
            "const PASSAGES: bool = " + str(second).lower() + ";\n" + (HERE / "play.rs").read_text()
        )
    return folder


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--export", action="store_true")
    levels = ["Clamp", "Passages", "Sections"]
    p.add_argument("--level", choices=[*levels, "Blank"])
    args = p.parse_args()
    base = args.out.resolve()
    base.mkdir(parents=True, exist_ok=False)
    for name in [args.level] if args.level else levels:
        with editor() as sh:
            folder = create(sh, base, name)
            print("Project", folder, flush=True)
        with editor() as sh:
            sh("open-project", path=str(folder))
            rows = sh(ID + "/inspect")["objects"]
            print("Reopened", len(rows), "objects", flush=True)
            if args.export:
                print(sh("build-game", path=str(base / "desktop"), fast=False), flush=True)


if __name__ == "__main__":
    main()

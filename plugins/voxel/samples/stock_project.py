"""Create temporary VOXEL projects through the installed Blockloom shell."""

import json
from pathlib import Path
import shutil

PLUGIN = "com.blockworked.voxel"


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


def command(process, command_name, **args):
    line = command_name + "".join(f" {k}={json.dumps(v)}" for k, v in args.items())
    process.stdin.write(line + "\n")
    process.stdin.flush()
    reply = json.loads(process.stdout.readline())
    if not reply["ok"]:
        raise RuntimeError(f"{command_name}: {reply['error']}")
    return reply["result"]


def create(sh, args, assets):
    location = args.folder.resolve()
    if (location / args.name).exists():
        raise RuntimeError("Project already exists: choose a new name")
    location.mkdir(exist_ok=True, parents=True)
    project = sh("create-project", name=args.name, location=str(location), mode="ThreeD")
    folder = Path(project["path"] if isinstance(project, dict) and "path" in project else location / args.name)
    package = folder / "plugins" / PLUGIN
    shutil.copytree(args.package, package)
    if assets is not None:
        shutil.copytree(assets, folder / "assets", dirs_exist_ok=True)
    sh("plugin-install", id=PLUGIN, source=f"path:plugins/{PLUGIN}", offline=True)
    return folder


def player(sh, folder, spawn, camera):
    result = sh("add-actor", shape="Capsule", name="Walker")
    actor = result["id"] if isinstance(result, dict) else result
    sh("save-project")
    for scene in (folder / "assets/scenes").glob("*.blockscene"):
        for other in json.loads(scene.read_text())["actors"]:
            if other["id"] != actor:
                sh("remove-actor", actorId=other["id"])
    sh("rename-actor", actorId=actor, name="Walker")
    sh("apply-player-preset", actorId=actor, preset=f"{camera}-person-3d")
    sh("set-actor-placement", actorId=actor, placement={"position": spawn})
    sh("add-plugin-component", actorId=actor, component=f"{PLUGIN}/viewer", payload={})
    sh("select-actor", actorId=actor)
    return actor


def add_script(sh, index, hat, *body, x=0):
    made = sh("add-strand", x=x, y=185 * index, instruction=hat)
    sid = made["id"] if isinstance(made, dict) else made
    for i, instruction in enumerate(body, 1):
        sh("add-instruction", strandId=sid, path=[{"index": i, "slot": None}], instruction=instruction)


def finish(sh, folder, actor):
    sh("save-project")
    sh("plugin-sync", offline=True)
    runtime = sh("build-project-runtime")
    print(json.dumps({"project": str(folder), "actor": actor, "runtime": runtime}))

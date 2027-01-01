#!/usr/bin/env python3
"""Exercise the public editor workflow in disposable projects. Play needs a display."""

import argparse
import json
import os
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from build import HERE, ID, blank, create, editor


def refuse(sh, message, cmd, **args):
    try:
        sh(cmd, **args)
    except RuntimeError as error:
        assert message in str(error), error
        return
    raise AssertionError(f"{cmd} accepted {args}")


def actor_in(folder):
    (scene,) = (folder / "assets/scenes").glob("*.blockscene")
    (actor,) = json.loads(scene.read_text())["actors"]
    return actor


def workflow(base):
    with editor() as sh:
        folder, owner = blank(sh, base, "Workshop")

        def edit(op="inspect", **kw):
            return sh(ID + "/" + op, **kw)

        assert edit()["objects"] == []
        edit(
            "box4",
            id="Block",
            x=0,
            y=0,
            z=0,
            w=0,
            hx=10,
            hy=30,
            hz=20,
            hw=8,
            parent="",
            color="#CCAA44",
            role="Fixed",
        )
        sh("import-assets", parent="assets", paths=[str(HERE / "weave.png")])
        edit("material", object="Block", image="assets/weave.png", plane="XW", period=20, roughness=30)
        first = edit()
        assert first["objects"][0]["texture"] == "assets/weave.png"
        edit("duplicate", object="Block", copy="Sibling", x=0, y=0, z=0, w=96)
        duplicate = edit()
        assert duplicate["objects"][1]["texture"] == "assets/weave.png"
        assert not duplicate["objects"][1]["visible"]
        sh("undo")
        assert edit() == first
        sh("redo")
        assert edit() == duplicate
        edit("view", slice=96, hints=True)
        before_pick = edit()
        assert [r["visible"] for r in before_pick["objects"]] == [False, True]
        hit = {
            "object": "Sibling",
            "owner": owner,
            "revision": before_pick["revision"],
            "ray": "[0,0,4,0,0,-1,10]",
        }
        sh("plugin-run-tool", plugin=ID, tool="pick", hit=hit)
        assert edit()["pick"]["point"] == [0, 0, 20, 96]
        refuse(sh, "Stale pick", "plugin-run-tool", plugin=ID, tool="pick", hit=hit)
        sh("undo")
        assert edit() == before_pick
        sh("undo")
        edit("view", slice=96, hints=True)
        assert edit()["revision"] != before_pick["revision"]
        refuse(sh, "Stale pick", "plugin-run-tool", plugin=ID, tool="pick", hit=hit)
        # A valid stamp cannot turn a hidden projection into a selectable surface.
        bad = dict(hit, object="Block", revision=edit()["revision"])
        refuse(sh, "Stale pick", "plugin-run-tool", plugin=ID, tool="pick", hit=bad)
        edit("focus", object="Block")
        edit("turn", object="Block", plane="XW", angle=90, second="YZ", degrees=-90, frame="World")
        edit("parent", object="Sibling", parent="Block")
        assert edit()["objects"][1]["world"] == duplicate["objects"][1]["world"]
        refuse(sh, "Cyclic", ID + "/parent", object="Block", parent="Sibling")
        edit("place", object="Block", x=1, y=2, z=3, w=4)
        assert edit()["objects"][1]["world"]["at"] == [1, 2, 3, 100]
        edit("tilt", pivot="Block", plane="YW", angle=30, second="XZ", degrees=-15, frame="World")
        edit("focus", object="Sibling")
        assert edit()["objects"][1]["visible"]
        assert edit()["slice"] != 100
        refuse(
            sh,
            "Overlapping planes",
            ID + "/turn",
            object="Block",
            plane="XW",
            angle=20,
            second="XY",
            degrees=10,
            frame="Local",
        )
        saved = edit()
        sh("save-project")
        sh("close-project")
    with editor() as sh:
        sh("open-project", path=str(folder))
        assert sh(ID + "/inspect") == saved
        actor = actor_in(folder)
        payload = next(
            c["record"]["payload"] for c in actor["components"] if c["component"] == "Plugin"
        )
        payload["scene"]["nodes"][0]["shape"] = {"kind": "TriangleSoup"}

        def blocked(reason):
            refuse(sh, reason, "run-project")
            refuse(sh, reason, "build-game", path=str(base / "rejected"), fast=False)
            sh("undo")
            assert sh(ID + "/inspect") == saved

        sh("set-plugin-component", actorId=owner, component=ID + "/Space", payload=payload)
        blocked("Unsupported 4D data")
        sh("set-actor-placement", actorId=owner, placement={"stretch": [1.0, 2.0, 1.0]})
        blocked("Unsupported owner transform")
        sh("duplicate-actor", actorId=owner)
        blocked("Multiple")
        parent = sh("add-actor", name="Parent", shape="Cuboid")
        key = parent["id"] if isinstance(parent, dict) else parent
        sh("set-actor-placement", actorId=key, placement={"scale": 2})
        sh("move-actor", actorId=owner, parent=key)
        blocked("Incompatible owner component Parent")
        sh("close-project")
    print("Workshop passed edits, undo branches, picks, cold reopen and refusals", flush=True)


def stop(sh):
    sh("stop-project")
    for _ in range(100):
        status = sh("get-state")["status"] or {}
        if not status.get("running") and not status.get("paused"):
            return
        time.sleep(0.05)
    raise RuntimeError("Play did not stop: check the runtime log")


def play(project, sample):
    with editor() as sh:
        sh("open-project", path=str(project))
        if sample:
            saved = sh(ID + "/inspect")
            commands = [s["instructions"][1]["kind"]["block"] for s in actor_in(project)["strands"]]
            assert "reset" in commands
            if project.name != "Sections":
                assert "grab" in commands
        sh("run-project")
        try:
            for _ in range(240):
                time.sleep(0.25)
                runtime = sh("plugin-diagnostics").get("runtime") or {}
                status = sh("get-state")["status"] or {}
                if (
                    status.get("running")
                    and status["time"] >= 1
                    and (not sample or runtime.get("tick", 0) >= 60)
                ):
                    break
            else:
                raise RuntimeError(f"{project.name} has no Play updates: {runtime}")
            plugins = runtime.get("plugins", {})
            if sample:
                stats = plugins[ID]
                assert stats["errors"] == 0, stats
                reporter = "read.normal" if project.name == "Sections" else "read.contact"
                assert stats["calls"][reporter]["count"] > 0
                if project.name != "Sections":
                    assert stats["calls"]["run.grab"]["count"] == 1
                refuse(sh, "running", ID + "/view", slice=0, hints=True)
            else:
                assert not plugins
            print(
                "Cold Play",
                project.name,
                round(status["time"], 2),
                "sec",
                f"{runtime['tick']} plugin ticks" if sample else "no plugin",
                flush=True,
            )
        finally:
            stop(sh)
        if sample:
            assert sh(ID + "/inspect") == saved
        sh("close-project")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--play", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="four-space-") as temp:
        base = Path(temp)
        os.environ["BLOCKLOOM_DATA_DIR"] = str(base / "data")
        workflow(base)
        if args.play:
            for mode in ["TwoD", "ThreeD"]:
                with editor() as sh:
                    sh("create-project", name=mode, location=temp, mode=mode)
                    sh("save-project")
                    sh("close-project")
                play(base / mode, False)
            for name in ["Clamp", "Passages", "Sections"]:
                with editor() as sh:
                    folder = create(sh, base, name)
                play(folder, True)


if __name__ == "__main__":
    main()

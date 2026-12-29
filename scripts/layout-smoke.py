#!/usr/bin/env python3
"""Create and export a garden or district in a fresh local folder."""
import argparse
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import tempfile
from zipfile import ZipFile

from smoke import Shell, ROOT, actors, check


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def record(folder):
    return json.loads((folder / ".blockloom/layout.json").read_text())["record"]


def inventory(folder):
    paths = ["project.blockloom", "Cargo.toml", "assets.index", ".blockloom/layout.json"]
    paths.extend(str(p.relative_to(folder)) for p in (folder / "assets").rglob("*") if p.is_file())
    return {p: sha(folder / p) for p in paths}


def native_export(call, project, source, folder, compiled):
    build = call("build-game", path=str(folder / "build"), fast=compiled)
    call("close-project")
    check(inventory(project) == source, "export changed the project")
    game = next(Path(build["dir"]).rglob("game.pack")).parent
    assets = {str(p.relative_to(game)): sha(p) for p in (game / "assets").rglob("*") if p.is_file()}
    check(assets == {k: v for k, v in source.items() if k.endswith(".blockprefab")}, "package assets differ")
    check(not (game / ".blockloom/layout.json").exists(), "authoring record shipped")
    check(build["compiled"] == compiled, "the build changed the requested block execution mode")
    root = Path(build["dir"])
    shipped = {p.relative_to(root).as_posix(): sha(p) for p in sorted(root.rglob("*")) if p.is_file()}
    if "linux" in build["target"]:
        name = project.name
        expected = {".blockloom-build", ".blockloom-player", name, f"{name}.desktop", f"{name}.png",
                    "game/game.pack", *(f"game/{key}" for key in assets)}
        if compiled:
            library = ".blockloom/build/libblockloom_logic.so"
            expected.add(f"game/{library}")
            check(sha(project / library) == shipped.get(f"game/{library}"), "different compiled logic")
        check(set(shipped) == expected, f"unexpected Linux inventory {set(shipped) ^ expected}")
    with ZipFile(build["archive"]) as archive:
        packed = {}
        for info in archive.infolist():
            if not info.is_dir():
                key = Path(info.filename).relative_to(root.name).as_posix()
                check(key not in packed, f"duplicate export entry {key}")
                with archive.open(info) as stream:
                    packed[key] = hashlib.file_digest(stream, "sha256").hexdigest()
        check(packed == shipped, "zip differs from the unpacked game")
        check(not any(p.endswith(".blockloom/layout.json") for p in packed), "record in archive")
    launcher = Path(build["binary"])
    player = root / ".blockloom-player"
    if not player.is_file():
        player = launcher
    return dict(
        build=build, launcher=sha(launcher), player=sha(player), pack=sha(game / "game.pack"),
        archive=sha(Path(build["archive"])), shipped=shipped,
    )


def editable_export(call, project, source, folder):
    editable = folder / f"{project.name}.zip"
    call("export-project", path=str(editable))
    with ZipFile(editable) as archive:
        paths = [info.filename for info in archive.infolist() if not info.is_dir()]
        check(len(set(paths)) == len(paths), "duplicate project entry")
        check(set(paths) == set(source) - {".blockloom/layout.json"}, "unexpected editable archive contents")
        for path, fingerprint in source.items():
            if path != ".blockloom/layout.json":
                check(hashlib.sha256(archive.read(path)).hexdigest() == fingerprint, path)
    return editable


def move_orchard(call, apply, current):
    status = call("layout-status")
    spec = status["spec"]
    spec.update(arrange=True, seed=2)
    preview = call("layout-preview", name="West Garden", spec=spec,
                   sourceFingerprint=status["sourceFingerprint"], expectedRevision=status["revision"])
    project = apply(preview)
    call("close-project")
    call("open-project", path=str(project))
    report = call("layout-analyze")["report"]
    check(report["digest"] == preview["report"]["digest"], "moved layout changed on reopen")
    ids = record(project)["ids"]
    before = current["ids"]
    removed = set(before) - set(ids)
    check(removed == {"room/orchard/south-1", "room/gallery/east-1"}, "unexpected wall changes")
    check(set(preview["report"]["retired"].values()) == {before[k] for k in removed}, "removal omitted")
    check(all(ids[k] == before[k] for k in ids.keys() & before.keys()), "surviving role lost its ID")
    check(set(ids.values()).isdisjoint(before[k] for k in removed), "retired ID reused")
    check(any(m["actor"] == "Mint courtyard" and m["to"] == [-320, 0] for m in preview["report"]["moved"]),
          "movement omitted")
    scene = json.loads(next((project / "assets/scenes").glob("*.blockscene")).read_text())
    actor = next(a for a in scene["actors"] if a["id"] == before["room/orchard/floor"])
    check(actor["name"] == "Mint courtyard" and "#18544B" in json.dumps(actor), "moved floor lost an edit")
    check(call("validate-project")["valid"], "moved project failed checkout validation")
    return dict(project=str(project), files=inventory(project), review=preview["report"])


def revise_district(call, apply, district, source):
    call("open-project", path=str(district))
    state = call("layout-status")
    spec = state["spec"]

    def proposal(required):
        spec["required"] = required
        return call("layout-preview", name="Early gates", spec=spec,
                    expectedRevision=state["revision"], sourceFingerprint=state["sourceFingerprint"])

    impossible = proposal(3)
    check(not impossible["token"] and "mint" in impossible["issue"]["message"], "third flower available")
    check(not (district.parent / "Early gates").exists(), "rejected rule created a copy")
    preview = proposal(1)
    rule = preview["report"]["requirement"]
    check(rule["from"] == 2 and rule["to"] == 1 and len(rule["blocks"]) == 4, "incomplete game edit")
    project = apply(preview)
    accepted = inventory(project)
    check(record(project)["ids"] == record(district)["ids"], "rule change lost actor identity")
    call("undo")
    check(record(project)["resolved"]["required"] == 2, "rule undo left a new recipe")
    check(not call("layout-analyze")["issue"], "rule undo left inconsistent blocks")
    call("redo")
    call("save-project")
    call("close-project")
    call("open-project", path=str(project))
    analysis = call("layout-analyze")["report"]
    check(analysis["route"] == ["entry", "rose", "entry", "hall", "bell"], "shortcut failed")
    check(analysis["digest"] == preview["report"]["digest"], "rule change did not survive reopening")
    check(call("validate-project")["valid"], "revised district failed validation")
    call("close-project")
    check(inventory(project) == accepted and inventory(district) == source, "rule edit changed other files")
    return dict(project=str(project), files=accepted, review=preview["report"], refusal=impossible["issue"])


def check_gate_edit(call, project, gate):
    path = next((project / "assets/scenes").glob("*.blockscene"))
    before = inventory(project)
    scene = json.loads(path.read_text())
    door = next(a for a in scene["actors"] if a["id"] == gate)
    strand = door["strands"][0]
    wait = strand["instructions"][1]
    check(wait["kind"]["type"] == "WaitUntil", "missing gate rule")
    wait["kind"]["condition"]["args"][1]["value"] = 2
    call("select-actor", actorId=gate)
    call("edit-instruction", strandId=strand["id"], path=[{"index": 1}], instruction=wait)
    call("save-project")
    edited = inventory(project)
    check(json.loads(path.read_text()) == scene, "editing the gate changed other blocks")
    issue = call("layout-analyze")["issue"]
    check(issue["status"] == "unknown" and issue["subject"] == "Copper gate", str(issue))
    rejected = call("layout-preview", name="Rejected rules")
    check(not rejected["token"] and rejected["issue"] == issue, "edited rules were accepted")
    check(inventory(project) == edited and not (project.parent / "Rejected rules").exists(),
          "a failed check altered the edited game")
    call("undo")
    call("save-project")
    check(inventory(project) == before and not call("layout-analyze")["issue"],
          "undo did not restore the playable rules")
    return issue


def run(shell, folder, compiled, fixed, district):
    def call(command, **args):
        params = [f"{key}={json.dumps(value, separators=(',', ':'))}" for key, value in args.items()]
        return shell.run(" ".join([command, *params]))["result"]

    def apply(review):
        check(review.get("token"), str(review.get("issue")))
        result = call("layout-apply", token=review["token"])
        check(result["path"] == review["destination"], "wrong copy opened")
        return Path(result["path"])

    if district:
        spec = json.loads((ROOT / "blockloom-core/src/layout/district.json").read_text())
        failures = {}
        for name in ("early entrance", "trapped flower"):
            broken = deepcopy(spec)
            if name == "early entrance":
                next(l for l in broken["links"] if l["a"] == "glade")["gate"] = False
            else:
                broken["required"] = 3
            rejection = call("layout-preview", name="Refused", spec=broken, location=str(folder))
            check(not rejection["token"] and rejection["issue"]["status"] == "impossible", name)
            check(not any(folder.iterdir()), f"{name} wrote files")
            failures[name] = rejection["issue"]
        proposal = call("layout-preview", spec=spec, name="Bell district", location=str(folder))
        project = apply(proposal)
        call("save-project")
        call("close-project")
        call("open-project", path=str(project))
        report = call("layout-analyze")["report"]
        check(report["digest"] == proposal["report"]["digest"], "district changed on reopen")
        check(report["actors"] == 225 and len(report["traversal"]["links"]) == 14, "district shape")
        check(report["route"] == ["entry", "rose", "lime", "rose", "entry", "hall", "bell"],
              "unexpected district route")
        check(not set(report["reachable_before_unlock"]).intersection(spec["protected"]), "gate bypass")
        check(call("validate-project")["valid"], "district failed checkout validation")
        source = inventory(project)
        editable = editable_export(call, project, source, folder)
        receipt = dict(
            rejections=failures, project=str(project), analysis=report, draft=spec,
            first_review=proposal["report"], editable=str(editable), project_archive=sha(editable),
            files=source, **native_export(call, project, source, folder, compiled),
        )
        receipt["revised"] = revise_district(call, apply, project, source)
        (folder / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        print(project)
        print(receipt["build"]["binary"])
        return
    spec = call("layout-status")["spec"]
    failures = {}
    for key, expected in [("flower count", "impossible"), ("unreachable gallery", "impossible"),
                          ("unresolved", "unknown"), ("overlap", "invalid")]:
        draft = deepcopy(spec)
        if key == "flower count":
            draft["required"] = 2
        elif key == "unreachable gallery":
            draft["links"] = [e for e in draft["links"] if "gallery" not in (e["a"], e["b"])]
        elif key == "unresolved":
            draft["intent"]["questions"] = ["Does the route also require a gamepad?"]
        else:
            draft["rooms"][1]["cell"] = draft["rooms"][0]["cell"]
        response = call("layout-preview", spec=draft, name="Rejected", location=str(folder))
        check(response["token"] is None and response["issue"]["status"] == expected, key)
        check(not any(folder.iterdir()), f"{key} wrote project files")
        failures[key] = response["issue"]
    if not fixed:
        spec.update(arrange=True, seed=26)
        spec["intent"].update(
            prefer="garden", weight=2, prefer_short=3, max_steps=3,
            site={"scale": 3, "minimum": 60},
            shortcuts=[{"a": "gallery", "b": "bell", "gate": False}],
        )
    for room in spec["rooms"]:
        if room["id"] == "orchard":
            room["style"] = "garden"
    preview = call("layout-preview", spec=spec, name="Bell Garden", location=str(folder))
    first = apply(preview)
    original = record(first)
    plan = original["resolved"]
    check({r["id"]: r["cell"] for r in plan["rooms"]} == {
        "entry": [0, 0], "orchard": [0, 1], "gallery": [-1, 0], "bell": [1, 0],
    }, "unexpected room placement")
    check(len(plan["links"]) == 3, "the protected bell has a bypass")
    if not fixed:
        check(preview["report"]["decisions"] >= 4 and preview["report"]["optimal"],
              "automatic placement did not complete")
        check(preview["report"]["levels"] == {"entry": 71, "bell": 61, "orchard": 75, "gallery": 77},
              "the generated levels do not match the terrain field")
    floor = original["ids"]["room/orchard/floor"]
    gate = original["ids"]["gate/bell/entry"]
    call("rename-actor", actorId=gate, name="Copper gate")
    call("set-actor-visual", actorId=gate, visual={"shape": "Rect", "size": [24, 112], "color": "#EFA55D"})
    call("rename-actor", actorId=floor, name="Mint courtyard")
    call("set-actor-visual", actorId=floor, visual={"shape": "Rect", "size": [320, 320], "color": "#18544B"})
    call("save-project")
    failures["edited gate"] = check_gate_edit(call, first, gate)
    call("close-project")
    call("open-project", path=str(first))
    saved = inventory(first)
    status = call("layout-status")
    updated = status["spec"]
    for room in updated["rooms"]:
        if room["id"] == "orchard":
            room["style"] = "stone"
    second = apply(call("layout-preview", spec=updated, expectedRevision=status["revision"],
                        sourceFingerprint=status["sourceFingerprint"],
                        name="Mint Garden"))
    check(inventory(first) == saved, "regeneration touched the original")
    call("close-project")
    call("open-project", path=str(second))
    current = record(second)
    check(current["ids"] == original["ids"], "regeneration lost actor identity")
    report = call("layout-analyze")
    check(not report["issue"], str(report["issue"]))
    check(report["report"]["actor_ids"]["Mint courtyard"] == floor, "rename lost")
    check(report["report"]["route"] == ["entry", "orchard", "entry", "bell"], "unexpected route")
    scene = json.loads(next((second / "assets/scenes").glob("*.blockscene")).read_text())
    actor = next(a for a in scene["actors"] if a["id"] == floor)
    check("#18544B" in json.dumps(actor), "visual override lost")

    def door(scene):
        return next(a for a in scene["actors"] if a["id"] == gate)

    authored = json.loads(next((first / "assets/scenes").glob("*.blockscene")).read_text())
    check(door(authored) == door(scene) and "#EFA55D" in json.dumps(door(scene)),
          "hand-edited gate changed during regeneration")
    source = inventory(second)
    check(call("validate-project")["valid"], "edited project failed checkout validation")
    editable = editable_export(call, second, source, folder)
    rearrangement = move_orchard(call, apply, current)
    check(inventory(second) == source, "rearrangement changed the source")
    call("close-project")
    call("import-project", path=str(editable))
    call("rename-actor", actorId=floor, name="Edited after import")
    call("save-project")
    check(call("validate-project")["valid"], "imported copy is invalid")
    imported = actors(shell.run("sync-status")["state"])
    check(any(a["name"] == "Edited after import" and a["id"] == floor for a in imported),
          "ordinary edit without recipe failed")
    call("close-project")
    check(source == inventory(second), "an import changed the original")
    call("open-project", path=str(second))
    receipt = dict(
        rejections=failures, original=str(first), project=str(second), source_files=saved,
        rearrangement=rearrangement,
        analysis=report["report"], draft=spec, first_review=preview["report"],
        editable=str(editable), project_archive=sha(editable), files=source,
        **native_export(call, second, source, folder, compiled),
    )
    (folder / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(second)
    print(receipt["build"]["binary"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="a new folder")
    parser.add_argument("--shell", type=Path, default=ROOT / "target/debug/blockloom-shell")
    parser.add_argument("--compiled", action="store_true")
    examples = parser.add_mutually_exclusive_group()
    examples.add_argument("--district", action="store_true", help="build the 12-room district instead")
    examples.add_argument("--fixed", action="store_true", help="keep the manual starting layout")
    args = parser.parse_args()
    root = args.destination.resolve()
    root.mkdir()
    with tempfile.TemporaryDirectory() as data:
        session = Shell(args.shell, False, dict(os.environ, BLOCKLOOM_DATA_DIR=data))
        try:
            run(session, root, args.compiled, args.fixed, args.district)
        finally:
            session.close()

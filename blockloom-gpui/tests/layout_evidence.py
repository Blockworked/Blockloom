#!/usr/bin/env python3
"""Check that two local keyboard runs still describe the same Linux demo."""
import argparse
import hashlib
import json
from pathlib import Path
import platform


def require(ok, where):
    if not ok:
        raise ValueError(f"Missing or stale {where}: rebuild and replay the same demo at both scales")


def digest(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def receipt_hash(exe):
    receipt = exe.parent.parent.parent / "receipt.json"
    return digest(receipt) if receipt.is_file() else None


def observations(folder):
    names = ["before.json", "after.json", "tape.json"]
    frames = [event["frame"] for event in json.loads((folder / "tape.json").read_text()) if "frame" in event]
    for frame in frames:
        require(Path(frame).name == frame, "frame name")
        names.extend((f"{frame}.png", f"{frame}.atspi.json"))
    return {name: digest(folder / name) for name in names}


def record_run(exe, receipt, folder, scale):
    """Only reached after the private player exits and the installed files are checked."""
    require(receipt_hash(exe) == receipt, "build receipt")
    result = dict(
        profile="linux-keyboard-v2", scale=scale, launcher=exe.name, machine=platform.machine(),
        build_receipt=receipt, observations=observations(folder),
    )
    (folder / "run.json").write_text(json.dumps(result, indent=2) + "\n")


def check_run(folder, receipt, fingerprint, name):
    run = json.loads((folder / "run.json").read_text())
    require(run["profile"] == "linux-keyboard-v2" and run["machine"] == "x86_64", "player profile")
    require(run["launcher"] == name and run["build_receipt"] == fingerprint, "build receipt")
    require(run["observations"] == observations(folder), "observations")
    for file in ("before.json", "after.json"):
        require(json.loads((folder / file).read_text()) == receipt["shipped"], file)
    tape = json.loads((folder / "tape.json").read_text())
    scale = run["scale"]
    keys = {event["key"] for event in tape if "key" in event}
    expected = set("adws") if scale == 1 else {"Left", "Right", "Up", "Down"}
    district = name == "Bell district"
    if district:
        expected.remove("s" if scale == 1 else "Down")
    require(expected | {"h"} <= keys, "keyboard inputs")
    if scale == 2:
        guided = [e["read"].split(".")[0] for e in tape
                  if "read" in e and "Near the center." in e["read"]]
        require(guided == (["Room 1", "Room 8"] if district else ["Room 2", "Room 4", "Room 2"]),
                "AT-SPI alignment")
    frames = [event["frame"] for event in tape if "frame" in event]
    middle = ["03-rose", "03-still-closed", "04-lime"] if district else ["03-return", "04-orchard"]
    require(frames == ["01-entry", "02-closed", "02-directions", *middle, "05-open", "06-bell",
                       "07-mint" if district else "07-late"], "ordered gameplay captures")
    status = json.loads((folder / "02-directions.atspi.json").read_text())
    sign = "Room 4. Exits up, down, left." if district else "Room 2. Exits up, left."
    require(any(n["role"] == "54" and sign in n["name"] and "To center go 130 px left." in n["name"]
                for n in status), "directions")
    return scale


def check(root, runs):
    manifest = root / "receipt.json"
    fingerprint = digest(manifest)
    receipt = json.loads(manifest.read_text())
    build = receipt["build"]
    name = Path(receipt["project"]).name
    require(name in ("Mint Garden", "Bell district"), "demo identity")
    require(build["target"] == "x86_64-unknown-linux-gnu", "target")
    project = root / name
    build_dir = root / "build" / f"{name} (Linux x64)"
    documents = [project / ".blockloom/layout.json"]
    for path in project.rglob("*"):
        if path.relative_to(project).parts[0] != ".blockloom" and path.is_file():
            documents.append(path)
    actual = {p.relative_to(project).as_posix(): digest(p) for p in documents}
    require(actual == receipt["files"], "project files")
    shipped = {p.relative_to(build_dir).as_posix(): digest(p) for p in build_dir.rglob("*") if p.is_file()}
    require(shipped == receipt["shipped"], "exported game")
    require(digest(project.with_suffix(".zip")) == receipt["project_archive"], "editable zip")
    require(digest(build_dir.with_suffix(".zip")) == receipt["archive"], "native zip")
    require(len(runs) == 2 and {check_run(run, receipt, fingerprint, name) for run in runs} == {1, 2},
            "pair of distinct text scales")
    require(fingerprint == digest(manifest), "build receipt")
    return dict(project=name, scene=receipt["analysis"]["digest"], game=shipped["game/game.pack"],
                player=shipped[".blockloom-player"], target=build["target"], compiled=build["compiled"],
                run_files=[digest(run / "run.json") for run in runs])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("demo", type=Path)
    parser.add_argument("walks", nargs=2, type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(check(args.demo, args.walks), indent=2))
    except (KeyError, TypeError, ValueError, OSError) as error:
        parser.exit(1, f"Unverified local evidence: {error}\n")

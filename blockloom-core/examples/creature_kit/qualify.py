"""Native black-box checks against an already-built kit and player, in a fresh directory."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from audit import audit, challenge


def run(*args, success=True):
    p = subprocess.run(args, capture_output=True, text=True, timeout=120)
    if (p.returncode == 0) != success:
        raise RuntimeError(f"{args} exited {p.returncode}\n{p.stdout}\n{p.stderr}")
    return p.stdout


def play(player, path, failure=None):
    log = run(player, "--test", path, success=failure is None)
    verdict, = [json.loads(line) for line in log.splitlines() if line.startswith("{")]
    if verdict["passed"] != (failure is None) or (failure and failure not in verdict["reason"]):
        raise RuntimeError(f"Unexpected native verdict {verdict}")
    print(path, verdict, flush=True)


def digest(review):
    return review.splitlines()[-1].split()[-2]


def check(kit, player, root, profile, export):
    base = root / f"{profile}-control"
    run(kit, "bird", profile, base)
    play(player, base / "game.pack")
    bad = root / f"{profile}-blocked"
    run(kit, "bird", profile, bad, "blocked", success=False)
    if "key strikes gate" not in (bad / "rejected.txt").read_text():
        raise RuntimeError("Expected the key to block the crossing")
    draft = root / f"{profile}-seed"
    preview = run(kit, "bird", profile, draft, "1", f"from={base / 'recipe.json'}")
    play(player, draft / "game.pack")
    # A stranger changes the grip's pose after generation.
    pack = json.loads((draft / "game.pack").read_text())
    actors = {a["name"]: a for a in pack["project"]["scenes"][0]["actors"]}
    broken = root / f"{profile}-displaced.pack"
    place = next(c for c in actors["key"]["components"] if c["component"] == "Place")
    place["placement"]["position"][0] += 1
    broken.write_text(json.dumps(pack))
    play(player, broken, "key X left")
    # Keep the pose but remove the eye's input. The key must stay unparented.
    place["placement"]["position"][0] -= 1
    # Keep eye motion, suppress only its range message.
    actors["eye"]["strands"] = json.loads(json.dumps(actors["eye"]["strands"]).replace(
        '"Handle in reach"', '"Out of reach"'))
    blind = root / f"{profile}-blind.pack"
    blind.write_text(json.dumps(pack))
    play(player, blind, "Jaw lost")
    # A flash without a call must not satisfy the receiver.
    actors["eye"]["strands"] = json.loads(json.dumps(actors["eye"]["strands"]).replace(
        '"Out of reach"', '"Handle in reach"'))
    crest = actors["crest"]
    crest["strands"] = json.loads(json.dumps(crest["strands"]).replace(
        '"Keywing call"', '"Silent"'))
    silent = root / f"{profile}-silent.pack"
    silent.write_text(json.dumps(pack))
    play(player, silent, "Missed the call")
    far = root / f"{profile}-far"
    run(kit, "bird", profile, far, "1", "far")
    play(player, far / "game.pack")
    saved = root / f"{profile}-accepted"
    run(kit, "accept", draft, digest(preview), saved)
    project = saved / "Scarlet keywing"
    play(player, project)
    imported = root / f"{profile}-reimport"
    again = run(kit, "reimport", project, imported)
    play(player, imported / "game.pack")
    undone = root / f"{profile}-undo"
    run(kit, "undo", draft, undone)
    if (undone / "game.pack").read_bytes() != (base / "game.pack").read_bytes():
        raise RuntimeError("Undo regenerated the parent")
    if export:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "build"
            run(kit, "export", project, player, out)
            result, = out.rglob("game.pack")
            exported = json.loads(result.read_text())
            audit(exported)
            challenge(exported)
            play(player, result)
            (root / f"{profile}-export.pack").write_bytes(result.read_bytes())
    # Alter the current source, leaving the proposal unchanged.
    source = project / "recipe.json"
    previous = source.read_bytes()
    source.write_bytes(previous + b"\n")
    run(kit, "accept", imported, digest(again), root / "stale", success=False)
    source.write_bytes(previous)
    scene, = project.rglob("*.blockscene")
    before = scene.read_bytes()
    edit = before.replace(b"#173048", b"#183F50")
    if edit == before:
        raise RuntimeError("Expected the stage background")
    scene.write_bytes(edit)
    stale = root / "stale-scene"
    run(kit, "accept", imported, digest(again), stale, success=False)
    if stale.exists() or scene.read_bytes() != edit:
        raise RuntimeError("A stale proposal changed authored work")
    updated = root / f"{profile}-artist"
    run(kit, "reimport", project, updated)
    edited = json.loads((updated / "game.pack").read_text())
    if edited["project"]["scenes"][0]["world"]["background"] != "#183F50":
        raise RuntimeError("Reimport lost an artist edit")
    play(player, updated / "game.pack")
    # Old projects play with a future recipe or with no kit metadata at all.
    legacy = root / f"{profile}-legacy"
    shutil.copytree(project, legacy)
    (legacy / "recipe.json").write_text('{"version":999}')
    play(player, legacy)
    for filename in ("recipe.json", "base.json", "rig.json"):
        (legacy / filename).unlink()
    play(player, legacy)
    run(kit, "reject", imported)
    run(kit, "accept", imported, digest(again), root / "rejected", success=False)
    play(player, project)


def marsh(kit, player, root, export):
    closed = root / "closed"
    run(kit, "dam", closed)
    play(player, closed / "game.pack")
    broken = root / "low-lift"
    run(kit, "review", broken, "-", "-", "wader.lift=40", success=False)
    if "Toe hits Reef" not in (broken / "rejected.txt").read_text():
        raise RuntimeError("Expected the low swing to hit the reef")
    pair = root / "pair"
    preview = run(kit, "review", pair, "2")
    play(player, pair / "game.pack")
    saved = root / "accepted"
    run(kit, "accept", pair, digest(preview), saved)
    project = saved / "Tide pools"
    play(player, project)
    imported = root / "pair-reimport"
    run(kit, "reimport", project, imported)
    play(player, imported / "game.pack")
    if export:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "build"
            run(kit, "export", project, player, out)
            result, = out.rglob("game.pack")
            audit(json.loads(result.read_text()))
            play(player, result)
            (root / "tide-export.pack").write_bytes(result.read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("kit", "player", "output"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--export", action="store_true")
    args = parser.parse_args()
    args.output.mkdir()
    for name in ("smooth", "cubic", "paper"):
        check(args.kit, args.player, args.output, name, args.export)
    marsh(args.kit, args.player, args.output, args.export)

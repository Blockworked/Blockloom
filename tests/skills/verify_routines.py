"""Exercise cold and exported storm scenes with the ordinary native player."""
import copy
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

from verify import executable


def read(path):
    return json.loads(path.read_text())


def run(player, root, path, passed, name="Check bound routine"):
    env = os.environ.copy()
    for key in ("BLOCKLOOM_DATA_DIR", "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"):
        env[key] = str(root)
    proc = subprocess.run([player, "--test", path, "--name", name, "--ticks", "480"],
                          cwd=root, env=env, capture_output=True, text=True, timeout=45)
    verdict = json.loads(proc.stdout)
    print(path.name, verdict)
    assert verdict["name"] == name and verdict["passed"] == passed
    assert proc.returncode == int(not passed)
    if not passed and name != "Probe":
        assert verdict["reason"].startswith("Routine incomplete")
    return verdict


def actor(scene, name):
    found, = [a for a in scene["actors"] if a["name"] == name]
    return found


def write(root, label, doc):
    game = doc["project"]
    game["scenes"][0]["actors"] = game["actors"]
    path = root / (label + ".pack")
    path.write_text(json.dumps(doc))
    return path


def probe(player, root, doc, seconds, obstacle):
    # Sample native reporters independently of the installed skill's test.
    doc = copy.deepcopy(doc)
    game = doc["project"]
    worker = actor(game, "Rowan")

    def text(value):
        return dict(kind="Text", value=value)

    def op(name, *args):
        return dict(kind="Op", op=name, args=args)

    fields = [text("probe|"), op("MyPosition", text("X")), text("|"),
              op("Verb", text("approach_result"))]
    if obstacle:
        wall = actor(game, "Landslide")
        fields += [text("|"), op("ActorPosition", text(wall["id"]), text("Z"))]
    kinds = [dict(type="WhenTestRuns", name="Probe"),
             dict(type="Wait", duration=dict(kind="Number", value=seconds)),
             dict(type="Verb", verb="fail_test", args=[op("Join", *fields)])]
    worker["strands"].append(dict(id=uuid.uuid4().hex, x=0, y=0, instructions=[
        dict(id=uuid.uuid4().hex, kind=kind) for kind in kinds]))
    source = write(root, f"probe-{seconds}", doc)
    result = run(player, root, source, False, "Probe")
    tag, x, outcome, *z = result["reason"].split("|")
    assert tag == "probe"
    return float(x), outcome, list(map(float, z))


def disruptions(player, root, doc, scenes):
    slip = copy.deepcopy(doc)
    slip["project"]["actors"].append(actor(read(scenes / "Slip.blockscene"), "Landslide"))
    run(player, root, write(root, "moving-wall", slip), False)
    early, state, z = probe(player, root, slip, .2, True)
    assert early > -1 and state == "walking" and z == [12]
    late, state, z = probe(player, root, slip, 1.8, True)
    assert early < late < 2 and state == "no route" and z == [0]

    recall = copy.deepcopy(doc)
    weather = actor(recall["project"], "Weather")
    weather["strands"].append(actor(read(scenes / "Recall.blockscene"), "Weather")["strands"][1])
    run(player, root, write(root, "recall", recall), False)
    before, state, _ = probe(player, root, recall, .2, False)
    assert before > -1 and state == "walking"
    stopped, state, _ = probe(player, root, recall, .8, False)
    assert before < stopped < 2 and state == "stopped"
    end, state, _ = probe(player, root, recall, 2., False)
    assert state == "stopped" and abs(end - stopped) < .01


def verify_review(review):
    data = read(review)
    source = Path(__file__).resolve().parent / "storm"
    index = source / "project.blockloom"
    files = [index] + [source / s["path"] for s in read(index)["scenes"]]
    assert sha256(b"".join(sha256(f.read_bytes()).digest() for f in files)).hexdigest() == data["source"]
    results = data["results"]
    assert data["draft"]["binding"] == dict(names=["Shelter", "Warn"], radius=4,
                                            proximity=True, approved=True, cancel_key=True)
    assert data["draft"]["rows"] == results["fit"] == ["Left", "Right"]
    assert data["draft"]["fallback"] == "Wait" and data["draft"]["budget"] == 180
    assert results["veto"].startswith("No gain")
    assert data["candidates"] == ["Always A", "Always B", "Side", "Manual", "Fit"]
    expected = {"Trail": "arrived", "Field": "no route", "Vale": "arrived",
                "Square": "no route", "Slip": "no route", "Recall": "stopped"}
    ticks = {}
    for key, layouts in (("practice", ["Trail", "Field"]),
                         ("pairs", ["Vale", "Square", "Slip", "Recall"])):
        pairs = results[key]
        assert [data["layouts"][pair["scene"]] for pair in pairs] == layouts
        for pair, layout in zip(pairs, layouts):
            near = layout in ("Square", "Field")
            chosen = ["left", "right"] + (["right" if near else "left"] * 3 if key == "pairs" else [])
            for trace, action in zip(pair["traces"], chosen, strict=True):
                out = trace["routine"]
                assert out["near"] == near and trace["observed"] == (1 if near else -1)
                assert trace["choice"] == action
                heard = action == "right" and near
                assert out["receipts"] == (["Ada (Ada heard)", "Kit (Kit heard)"] if heard else [])
                terminal = expected[layout] if action == "left" else (
                    "2/2 acknowledged" if heard else "Outside range")
                assert out["terminal"] == terminal
                assert trace["won"] == (terminal == "arrived" or heard)
                assert trace["ticks"] <= 180 and out["elapsed"] < 3
                if terminal == "arrived":
                    assert trace["arrival"] == terminal and out["remaining"] <= .85
            if key == "pairs":
                assert pair["traces"][3] == pair["traces"][4]
                ticks[layout] = pair["traces"][3]["ticks"]
    return ticks


def main(player, review, vale, shelter, square, bell):
    if not __debug__:
        raise RuntimeError("Assertions disabled: run without Python optimization")
    ticks = verify_review(review)
    scenes = Path(__file__).resolve().parent / "storm/assets/scenes"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for project, pack, title in ((vale, shelter, "Vale"), (square, bell, "Square")):
            index = read(project / "project.blockloom")
            doc = read(pack)
            game = doc["project"]
            scene, = game["scenes"]
            ref, = [s for s in index["scenes"] if s["id"] == index["active_scene"]]
            path = (project / ref["path"]).resolve()
            assert path.is_relative_to(project)
            saved = read(path)
            assert game["id"] == index["id"] and scene["name"] == title
            assert saved["id"] == scene["id"] == game["active_scene"] == game["default_scene"]
            assert game["actors"] == scene["actors"]
            assert executable(game["actors"]) == executable(saved["actors"])
            assert all(key not in pack.read_text() for key in
                       ("JobSpot", "skill_lab", "skill-reviews", "fail_test", "Practice"))
            original = read(scenes / f"{title}.blockscene")
            for a in original["actors"]:
                current = actor(game, a["name"])["strands"]
                assert executable(current[:len(a["strands"])]) == a["strands"]
                assert (len(current) > len(a["strands"])) == (a["name"] == "Rowan")
            cold = run(player, root, project, True)
            assert cold == run(player, root, pack, True) and cold["ticks"] == ticks[title]
            if title == "Vale":
                disruptions(player, root, doc, scenes)
            else:
                for villager in ("Ada", "Kit"):
                    missing = copy.deepcopy(doc)
                    actor(missing["project"], villager)["strands"].clear()
                    run(player, root, write(root, "without-" + villager, missing), False)


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))

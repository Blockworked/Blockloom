"""Run against the built editor example and native headless player."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile


lab, player = map(lambda p: Path(p).resolve(), sys.argv[1:])


def session(folder, *commands):
    p = subprocess.run([lab, folder, player], text=True, check=True,
                       input="\n".join((*commands, "quit", "")),
                       capture_output=True, timeout=240)
    print(p.stdout)
    assert not p.stderr, p.stderr
    return p.stdout


def check_asset(generation):
    project = generation / "project"
    game = generation / "game.pack"
    payload = json.loads(game.read_text())
    assert not payload.get("plugins")
    for name in ["Inspect", "practice", "lineage", "evaluation", "review.json"]:
        assert name not in game.read_text(), name
    assert len(json.loads((generation / "parity.json").read_text())[2]) == 5
    results = []
    for artifact in [project, game]:
        p = subprocess.run([player, "--test", artifact, "--name", "Check service"],
                           text=True, capture_output=True, timeout=20)
        print(artifact, p.stdout)
        assert p.returncode == 0, (p.stdout, p.stderr)
        results.append(json.loads(p.stdout))
    assert results[0] == results[1] and results[0]["passed"]


def ordinary_projects(root):
    golden = Path(__file__).resolve().parents[2] / "tests/fixtures/golden"
    for source in ("editor-baseline/expected", "kitchen-3d/input"):
        base = golden / source
        index = json.loads((base / "project.blockloom").read_text())
        ref = index["scenes"][0]
        scene = json.loads((base / ref["path"]).read_text())
        # Run only the stock physical actor with an isolated playmode test.
        scene["actors"] = scene["actors"][:1]
        scene["actors"][0]["strands"] = [{
            "id": "smoke", "x": 0, "y": 0, "instructions": [
                {"id": "hat", "kind": {"type": "WhenTestRuns", "name": "Ordinary"}},
                {"id": "delay", "kind": {"type": "Wait", "duration": {"kind": "Number", "value": 0.2}}},
                {"id": "pass", "kind": {"type": "Verb", "verb": "pass_test", "args": []}},
            ]
        }]
        folder = root / ref["mode"]
        scene_path = folder / ref["path"]
        scene_path.parent.mkdir(parents=True)
        scene_path.write_text(json.dumps(scene))
        index = dict(id=index["id"], name="Ordinary", scenes=[ref],
                     active_scene=ref["id"], default_scene=ref["id"])
        (folder / "project.blockloom").write_text(json.dumps(index))
        subprocess.run([player, "--test", folder, "--name", "Ordinary"], check=True)


def exercise(root):
    ordinary_projects(root)
    for starter in ["orchard", "gatehouse"]:
        folder = root / starter
        session(folder, starter, "author", "preview", "reject")
        assert not (folder / "active.json").exists()
        report = session(folder, "practice", "replay 0", "replay 6", "replay 9",
                         "accept fit", "accept rule")
        assert "No gain" in report and "Active project" in report
        v1 = folder / "v1"
        check_asset(v1)
        _, _, _, panel = json.loads((v1 / "review.json").read_text())
        assert len(panel["practice"]) == 16
        assert len(panel["rows"]) == 24
        for case, traces in panel["rows"]:
            assert len(traces) == 4 and traces[1] == traces[2] == traces[3]
            assert traces[1]["success"] == (case["fault"] in ("Clear", "Retry")), case
        session(folder, "edit", 'manual ["Wait","Left","Right","Wait"]',
                "edit", "signal 4", "author", "accept manual")
        check_asset(folder / "v2")
        session(folder, "rollback 1")
        active = json.loads((folder / "active.json").read_text())
        assert active["active"] == 1 and active["number"] == 3
        check_asset(v1)

        # Make a real external edit after the review opened.
        with subprocess.Popen([lab, folder, player], text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            proc.stdin.write("author\n")
            proc.stdin.flush()
            while True:
                line = proc.stdout.readline()
                assert line, proc.stderr.read()
                if "accept manual" in line:
                    break
            config = folder / "workshop.json"
            doc = json.loads(config.read_text())
            doc["play"]["radius"] = 14
            config.write_text(json.dumps(doc))
            _, errors = proc.communicate("accept manual\nquit\n", timeout=60)
            assert "changed" in errors, errors
        assert json.loads((folder / "active.json").read_text()) == active


subprocess.run([lab, "--check", player], check=True)
with tempfile.TemporaryDirectory() as sandbox:
    exercise(Path(sandbox))
print("Skill Lab workflow passed")

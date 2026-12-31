"""Black-box checks on the saved Studio review, cold project and exported pack."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def test(player, source, root, expected):
    output = subprocess.run(
        [player, "--test", source, "--name", "Check station service", "--ticks", "480"],
        cwd=root, capture_output=True, text=True, timeout=45,
        env={**os.environ, **dict.fromkeys(
            ["HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "BLOCKLOOM_DATA_DIR"], str(root))},
    )
    verdict = json.loads(output.stdout)
    assert verdict["passed"] == expected and output.returncode == int(not expected), (
        verdict, output.stderr)
    print(source.name, verdict)
    return verdict


def executable(value):
    # Loading normalizes the editor's disconnected socket defaults.
    if isinstance(value, list):
        return [executable(item) for item in value]
    if isinstance(value, dict):
        return {k: executable(v) for k, v in value.items()
                if not (k == "saved" and value.get("kind") == "Op")}
    return value


def main(player, review, project, pack):
    if not __debug__:
        raise RuntimeError("Assertions disabled: run without Python optimization")
    data = json.loads(review.read_text())
    document = json.loads(pack.read_text())
    assert document["pack"] >= 1
    game = document["project"]
    scene, = game["scenes"]
    assert scene["id"] == game["active_scene"] == game["default_scene"]
    assert scene["actors"] == game["actors"]
    index = json.loads((project / "project.blockloom").read_text())
    assert (game["id"], game["name"]) == (index["id"], index["name"]), "wrong project"
    ref, = [s for s in index["scenes"] if s["id"] == index["active_scene"]]
    source = (project / ref["path"]).resolve()
    assert source.is_relative_to(project)
    saved = json.loads(source.read_text())
    assert scene["id"] == ref["id"] == saved["id"], "wrong scene"
    assert scene["name"] == data["layouts"][data["results"]["pairs"][0]["scene"]]
    assert executable(scene["actors"]) == executable(saved["actors"]), "wrong behavior"
    assert set(data["draft"]["ids"]) <= {a["id"] for a in scene["actors"]}
    assert "fail_test" not in pack.read_text()
    assert all(word not in pack.read_text() for word in ("skill-reviews", "skill_lab", "practice", "Fit"))
    pairs = data["results"]["pairs"]
    assert len(pairs) == 2
    trained = bool(data["results"]["practice"])
    expected = [[False, True, False, not trained], [True, False, False, not trained]]
    if trained:
        assert data["results"]["fit"] == ["Right", "Left"]
        assert data["results"]["veto"] is None
        assert len(data["results"]["practice"]) == 2
        for row in expected:
            row.append(True)
    for pair, wins in zip(pairs, expected, strict=True):
        for t, won in zip(pair["traces"], wins, strict=True):
            assert t["won"] == won
            if won:
                assert t["arrival"] == "arrived" and t["board"] == "accepted"
                assert t["claim"] and t["ticks"] <= data["draft"]["budget"]
                goal = t["before"].copy()
                goal[int(t["choice"] == "right")] += 1 if data["draft"]["raise"] else -1
                assert t["after"] == goal
            else:
                assert t["arrival"] == "no route" and t["board"] == "none"
                assert t["before"] == t["after"]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        cold = test(player, project, root, True)
        assert test(player, pack, root, True) == cold
        assert cold["ticks"] == pairs[0]["traces"][-1]["ticks"]
        if not trained:
            for actors in (scene["actors"], game["actors"]):
                terrain, = [c for a in actors for c in a["components"] if c["component"] == "Terrain"]
                terrain["terrain"]["collision"] = False
            broken = root / "no-ground.pack"
            broken.write_text(json.dumps(document))
            failure = test(player, broken, root, False)
            assert failure["reason"].startswith("Station did not move")


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))

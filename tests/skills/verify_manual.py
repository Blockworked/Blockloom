"""Read-only verification of a Studio manual binding, saved project and active scene export."""
from pathlib import Path
import sys
import tempfile

from verify import executable
from verify_routines import read, run


def main(player, review, project, pack):
    if not __debug__:
        raise RuntimeError("Assertions disabled: run without Python optimization")
    data = read(review)
    draft = data["draft"]
    assert draft["binding"]["approved"]
    index = read(project / "project.blockloom")
    ref, = [s for s in index["scenes"] if s["id"] == index["active_scene"]]
    source = (project / ref["path"]).resolve()
    assert source.is_relative_to(project)
    saved = read(source)
    doc = read(pack)
    assert doc["pack"] >= 1
    game = doc["project"]
    assert (game["id"], game["name"]) == (index["id"], index["name"]), "wrong project"
    scene, = game["scenes"]
    assert scene["id"] == game["active_scene"] == game["default_scene"]
    assert scene["id"] == ref["id"] == saved["id"], "wrong scene"
    assert scene["actors"] == game["actors"]
    assert executable(scene["actors"]) == executable(saved["actors"]), "wrong behavior"
    assert not any(s in pack.read_text() for s in ("fail_test", "skill_lab", "skill-reviews"))
    worker, = [a for a in scene["actors"] if a["id"] == draft["ids"][0]]
    handlers = {}
    for strand in worker["strands"]:
        blocks = [i["kind"] for i in strand["instructions"]]
        if len(blocks) == 2 and blocks[0]["type"] == "WhenMessage":
            handlers[blocks[0]["name"]] = blocks[1]
    walk, send = (handlers[name] for name in draft["binding"]["names"])
    assert walk["verb"] == "approach" and send["type"] == "Broadcast"
    pair, = [p for p in data["results"]["pairs"] if data["layouts"][p["scene"]] == saved["name"]]
    manual = pair["traces"][data["candidates"].index("Manual")]
    assert manual["won"] and manual["ticks"] <= draft["budget"]
    proof = manual["routine"]
    assert proof["elapsed"] < draft["budget"] / 60
    if manual["choice"] == "left":
        assert proof["terminal"] == manual["arrival"] == "arrived"
        assert not proof["receipts"]
    else:
        assert manual["choice"] == "right" and proof["near"]
        receipts = []
        for actor in scene["actors"]:
            for strand in actor["strands"]:
                ops = [i["kind"] for i in strand["instructions"]]
                if ops and ops[0] == {"type": "WhenMessage", "name": send["name"]}:
                    assert [op["type"] for op in ops] == ["WhenMessage", "Say", "Broadcast"]
                    receipts.append(f'{actor["name"]} ({ops[-1]["name"]})')
        assert receipts and sorted(receipts) == sorted(proof["receipts"])
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        cold = run(player, root, project, True)
        assert cold == run(player, root, pack, True)
        assert cold["ticks"] == manual["ticks"]


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))

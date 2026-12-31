#!/usr/bin/env python3
"""Drive the native bridge across independent processes in a disposable profile."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(player, root):
    env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(root))
    legacy = root / "blockloom/saves/bridge.json"
    legacy.parent.mkdir(parents=True)
    legacy.write_bytes(b'{"globals":{},"actors":{}}')
    family = root / "blockloom/checkpoints/bridge"
    heads = family / "heads"

    def run(*steps, new=False, error=None):
        result = subprocess.run(
            [player, "--checkpoint-bridge", *(["--new"] if new else []), "--batch", *steps],
            env=env, text=True, capture_output=True, timeout=30,
        )
        assert legacy.read_bytes() == b'{"globals":{},"actors":{}}'
        if error:
            assert result.returncode != 0 and error in result.stderr, result
            return
        assert result.returncode == 0, result
        rows = [json.loads(line) for line in result.stdout.splitlines()]
        assert len(rows) == len(steps) + 1
        return rows

    def verify(row):
        branch = row["branch"]
        player, cart, broken, coins, route, turn = {
            1: (-2, -3, False, 0, "Waiting", 0),
            2: (-2, -5, True, 1, {"Diverted": {"branch": 2, "turn": 1}}, 1),
            3: (2, 4, False, 3, {"Delivered": {"branch": 3, "turn": 4}}, 4),
        }[branch]
        assert row["name"] == ["Crossing", "A", "B"][branch - 1]
        assert row["origin"] == ("Root" if branch == 1 else {"Fork": {"branch": 1, "turn": 0}})
        assert row["turn"] == turn
        assert row["room"] == dict(player=player, cart=cart, broken=broken, coins=coins, route=route)
        assert row["actors"] == {
            "bridge": [0, not broken], "player": [player * 80, True], "cart": [cart * 80, True]
        }

    run(error="--new")
    run("save", new=True)
    root_record = json.loads(heads.read_bytes()[32:])["branches"][0]
    rows = run("fork=A", "break", "switch=1", "fork=B", *(["right"] * 4))
    for row in (rows[0], rows[2], rows[3], rows[-1]):
        verify(row)
    assert json.loads(heads.read_bytes()[32:])["branches"][0] == root_record
    print("Parent unchanged, A diverted, B delivered")
    junk = family / ".unrecognized"
    junk.write_bytes(b"leave me")
    for cold in (1, 2):
        rows = run(*(["switch=2", "switch=1", "switch=3"] * 4))
        assert [r["branch"] for r in rows] == [3] + [2, 1, 3] * 4
        for row in rows:
            verify(row)
        print(f"Cold open {cold}: 12 switches with exact room, effect and actor checks")
    run("switch=2")
    before = heads.read_bytes()
    run("right", error="Bridge out")
    run("break", error="Cannot cut")
    run("switch=999", error="Unknown branch")
    assert heads.read_bytes() == before
    run("switch=3", "left", "right", "save", "fork=A")
    assert run()[0]["room"] == rows[-1]["room"]
    run("delete=1")
    for _ in range(2):
        rows = run("switch=2", "switch=3")
        verify(rows[1])
        assert rows[2]["room"]["coins"] == 3
    run("switch=1", error="deleted")
    heads.write_bytes(b"unreadable")
    run("save", error="Invalid checkpoint")
    run(new=True, error="Cannot create")
    assert heads.read_bytes() == b"unreadable" and junk.read_bytes() == b"leave me"
    print("Blocked crossing, duplicate name, retired parent and failed reads passed")


if __name__ == "__main__":
    player = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/blockloom-runtime").resolve()
    with tempfile.TemporaryDirectory(prefix="bridge-") as directory:
        check(player, Path(directory))

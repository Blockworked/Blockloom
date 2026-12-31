#!/usr/bin/env python3
"""Drive the native bridge across independent processes in a disposable profile."""

import hashlib
from itertools import permutations
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def driver(player, root, room):
    env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(root), HOME=str(root),
               BLOCKLOOM_HUB_DIR=str(root / "hub"), XDG_DATA_HOME=str(root / "data"),
               XDG_CONFIG_HOME=str(root / "config"), XDG_CACHE_HOME=str(root / "cache"))
    legacy = root / "blockloom/saves/bridge.json"
    legacy.parent.mkdir(parents=True)
    legacy.write_bytes(b'{"globals":{},"actors":{}}')
    family = root / "blockloom/checkpoints" / room
    heads = family / "heads"

    def run(*steps, new=False, error=None):
        result = subprocess.run(
            [player, "--checkpoint-" + room, *(["--new"] if new else []), "--batch", *steps],
            env=env, text=True, capture_output=True, timeout=30,
        )
        assert legacy.read_bytes() == b'{"globals":{},"actors":{}}'
        if error:
            assert result.returncode != 0 and error in result.stderr, result
            return
        assert result.returncode == 0, result
        rows = [json.loads(line) for line in result.stdout.splitlines()]
        assert len(rows) == len(steps) + 1
        for row in rows:
            assert row["controls"] == int(row["controlled"])
            if row["phase"] in ("Transit", "Ready"):
                assert row["holder"] is None
                assert not any(visible for _, visible in row["actors"].values())
            if row["phase"] != "Unbound":
                if row["controlled"]:
                    assert row["holder"] == row["branch"]
                assert row["spendable"] == (row["controlled"] and row["spent"] is None)
            if row["archive"]:
                assert not row["controlled"]
                assert not any(visible for _, visible in row["actors"].values())
        return rows

    return run, heads


def check(player, root):
    run, heads = driver(player, root, "bridge")
    family = heads.parent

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
        if branch != 1:
            kind = next(iter(route))
            event = row["room"]["route"][kind]
            assert event["point"] == route[kind]
            assert event["id"]["sequence"] == {2: 3, 3: 9}[branch]
            route = {kind: event}
        assert {k: v for k, v in row["room"].items() if k != "project"} == dict(
            player=player, cart=cart, broken=broken, coins=coins, route=route
        )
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


def evidence(player, root):
    run, heads = driver(player, root, "bridge")
    rows = run("key=q", "key=w", "cut", "save", "key=e", "fork=Visit", "right", new=True)
    original = rows[1]["room"]
    broken = rows[3]["room"]
    # The third branch is deliberately left over the gap.
    run("switch=2")
    before = heads.read_bytes()
    archive = run("archive")[-1]
    assert archive["display"] == original and archive["room"] == broken
    assert run("archive", "archive")[-1]["display"] == broken
    assert run("archive", "close")[-1]["room"] == broken
    run("archive", "right", error="Read-only")
    assert heads.read_bytes() == before
    note = run("archive", "import")[-1]
    assert note["observation"]["source"] == archive["archive"]
    assert note["room"] == broken and note["turn"] == 2
    run("archive", "import", error="already held")
    assert run()[0]["observation"] == note["observation"]
    viewed = run("evidence", "close")
    assert viewed[1]["archive"] == archive["archive"] and viewed[2]["room"] == broken
    print("Recording inspected without writes, one note imported, bridge still broken")

    before = heads.read_bytes()
    run("bind", error="Blocked branch #3")
    assert heads.read_bytes() == before
    assert run("switch=3", "left", "switch=2", "bind", "depart=3")[-1]["phase"] == "Transit"
    before = heads.read_bytes()
    run("activate", error="Stale landing")
    run("switch=3", error="suspended")
    run("delete=3", error="suspended")
    assert heads.read_bytes() == before
    assert run("cancel")[-1]["holder"] == 2
    run("spend", error="suspended")
    rows = run("acknowledge", "depart=1")
    assert rows[1]["spendable"] and rows[2]["holder"] is None
    assert run("ready")[-1]["ready"]
    for _ in range(2):
        opened = run()[0]
        assert opened["phase"] == "Ready" and not opened["ready"]
    run("activate", error="Stale landing")
    activated = run("ready", "activate")[-1]
    assert activated["holder"] == 1 and not activated["controlled"]
    assert activated["room"] == original
    run("cancel", error="Wrong transfer")
    run("spend", error="suspended")
    assert run("acknowledge")[-1]["spendable"]
    run("spend", error="suspended")
    spent = run("acknowledge", "spend")[-1]["spent"]
    assert spent["point"] == {"branch": 1, "turn": 0}
    for _ in range(2):
        assert run()[0]["spent"] == spent
    run("acknowledge", "spend", error="Ticket unavailable")
    returned = run("acknowledge", "depart=2", "ready", "activate", "acknowledge")[-1]
    assert returned["room"] == broken and returned["spent"] == spent
    assert returned["observation"] == note["observation"]
    assert not returned["spendable"]
    print("Blocked binding, cancel, fresh readiness and ACK, spend once and return passed")


def disk_failures(player, root):
    run, heads = driver(player, root, "bridge")
    family = heads.parent
    run("save", "fork=Child", "break", new=True)
    previous = heads.read_bytes()
    staging = family / ".abandoned"
    staging.write_bytes(previous)
    if sys.platform.startswith("linux") and os.geteuid() != 0:
        for target, mode, action in [(heads, 0, "save"), (family, 0o500, "delete=1")]:
            original = target.stat().st_mode
            target.chmod(mode)
            try:
                run(action, error="Checkpoint storage error")
            finally:
                target.chmod(original)
            for _ in range(2):
                assert run()[0]["branch"] == 2
                assert heads.read_bytes() == previous
        print("Denied actual reads and directory writes. Two reopens preserved the original bytes.")
    else:
        print("Filesystem permission checks require an unprivileged Linux account.")
    run("delete=1")
    retained = heads.read_bytes()
    for _ in range(2):
        child, = run()
        assert child["room"]["broken"] and child["room"]["coins"] == 1
        assert child["origin"] == {"Fork": {"branch": 1, "turn": 0}}
    for missing in [True, False]:
        data = json.loads(retained[32:])
        if missing:
            data["branches"][0]["checkpoints"] = []
        else:
            data["branches"][1]["origin"]["Fork"]["branch"] = 2
        body = json.dumps(data, separators=(",", ":")).encode()
        damaged = hashlib.sha256(body).digest() + body
        heads.write_bytes(damaged)
        for _ in range(2):
            run("save", error="Invalid checkpoint history")
        run(new=True, error="Cannot create")
        assert heads.read_bytes() == damaged and staging.read_bytes() == previous
    print("Retirement, missing pinned record and cycle checks passed. A valid abandoned file stayed untouched.")


def occurrence(player, root):
    run, heads = driver(player, root, "bridge")
    rows = run("save", "fork=Twin", "save", "switch=1", "fork=Twin", "save",
               "switch=1", "fork=Reader", "cut", new=True)
    before = heads.read_bytes()
    viewed = run("archive", "archive", "archive")
    assert heads.read_bytes() == before
    left, right = [row["archive"] for row in viewed[-2:]]
    assert viewed[-2]["display"] == viewed[-1]["display"] == rows[0]["room"]
    assert left["point"] == {"branch": 2, "turn": 0}
    assert right["point"] == {"branch": 3, "turn": 0}
    assert left["id"]["sequence"] == 3 and right["id"]["sequence"] == 6
    saved = run("archive", "archive", "archive", "import")[-1]
    note = saved["observation"]
    assert note["source"] == right and note["recipient"] == {"branch": 4, "turn": 2}
    assert note["id"]["sequence"] == 10 and saved["room"] == rows[-1]["room"]
    # Advance and retire the witness. Retire the recipient after forking from its note.
    later = run("switch=3", "cut", "switch=4", "delete=3", "save", "fork=Twin", "delete=4")
    assert later[2]["room"]["broken"] and later[-1]["branch"] == 5
    before = heads.read_bytes()
    for _ in range(2):
        opened, seen, closed = run("evidence", "close")
        assert opened["observation"] == closed["observation"] == note
        assert seen["archive"] == right and seen["display"] == rows[0]["room"]
        assert closed["room"] == saved["room"]
        assert heads.read_bytes() == before
    print("Equal names, turns and room values kept distinct evidence across two retirements")


def round_trips(player, root):
    run, _ = driver(player, root, "bridge")
    rows = run("save", "fork=Copy", "switch=1", "fork=Copy", "switch=1",
               "bind", "right", "right", "right", "right", "save", new=True)
    payouts = {1: rows[-1]["room"]["route"]}
    receipt = None
    for trip in range(1, 16):
        target = trip % 3 + 1
        depart = f"depart={target}"
        steps = ["acknowledge", depart, "ready"]
        if trip % 4 == 2:
            steps.extend(["cancel", "acknowledge", depart, "ready"])
        steps.extend(["activate", "acknowledge"])
        if trip == 1:
            steps.extend(["cut", "archive", "import"])
        if trip == 2:
            steps.extend(["archive", "import", "right", "right", "right", "right"])
        if trip == 4:
            steps.append("spend")
        steps.extend(["left", "right", "save"])
        rows = run(*steps)
        assert not rows[0]["controlled"] and not rows[0]["spendable"]
        landed = rows[-1]
        assert landed["branch"] == target and landed["controlled"]
        assert landed["spendable"] == (trip < 4)
        route = landed["room"]["route"]
        assert route == payouts.setdefault(target, route)
        assert landed["room"]["coins"] == (1 if target == 2 else 3)
        if trip == 4:
            receipt = landed["spent"]
            assert receipt["point"]["branch"] == 2
        assert landed["spent"] == receipt
    assert payouts[1]["Delivered"]["id"] != payouts[3]["Delivered"]["id"]
    print("15 trips with cold acknowledgements, four cancellations and one spend passed")


def observed_moves(player, root):
    run, heads = driver(player, root, "supply")
    run("advance", "advance", "save", "fork=Ropes", "break", "save", new=True)
    before = heads.read_bytes()
    run("key=v", error="No authorized note")
    run("archive", "key=v", error="Read-only")
    assert heads.read_bytes() == before
    # An intact recording advances the broken room's clock.
    west = run("archive", "import", "key=v")[-1]
    assert west["room"]["broken"] and west["room"]["coins"] == 1
    assert west["room"]["supply"]["tick"] == 3 and west["room"]["supply"]["stock"] == 2
    assert west["room"]["player"] == -2
    # A broken recording makes the intact room walk left instead.
    east = run("switch=1", "archive", "archive", "import", "key=v")[-1]
    assert not east["room"]["broken"] and east["room"]["coins"] == 0
    assert east["room"]["supply"]["tick"] == 2 and east["room"]["player"] == -3
    for _ in range(2):
        parent, child, parent_again = run("switch=2", "switch=1")
        for row, expected in [(parent, east), (child, west), (parent_again, east)]:
            assert row["observation"] == expected["observation"]
            assert row["room"] == expected["room"]
    print("Opposite observations chose distinct local actions. Both sources and payouts stayed fixed.")


def interleavings(player, root):
    total = 0
    # One import, plus either a cut and two ticks or four steps and one tick.
    for move, count, ticks, coins, kind in [("cut", 1, 2, 1, "Diverted"),
                                            ("right", 4, 1, 3, "Delivered")]:
        for order in sorted(set(permutations([move] * count + ["advance"] * ticks + ["observe"]))):
            total += 1
            run, _ = driver(player, root / str(total), "supply")
            keys = ["advance", "advance", "save", "fork=Copy"]
            for action in order:
                keys.extend(["archive", "import"] if action == "observe" else [action])
            rows = run(*keys, "save", "fork=Copy", new=True)
            past = rows[3]["room"]
            state = rows[-1]["room"]
            assert state == rows[-2]["room"] and state["coins"] == coins
            assert state["supply"]["tick"] == 2 + ticks and state["supply"]["stock"] == 2
            paid = state["route"][kind]
            assert paid["point"] == {"branch": 2, "turn": len(order) - order[::-1].index(move)}
            note = rows[-1]["observation"]
            assert note == rows[-2]["observation"]
            assert note["source"]["point"] == {"branch": 1, "turn": 2}
            assert note["recipient"] == {"branch": 2, "turn": order.index("observe") + 1}
            assert paid["id"] not in [note["id"], note["source"]["id"]]
            travel = run("bind", "depart=1", "ready", "activate", "acknowledge", "spend",
                         "depart=2", "ready", "activate", "acknowledge", "advance", "save",
                         "depart=3", "ready", "activate", "acknowledge")
            assert travel[5]["room"] == past and travel[6]["spent"] is not None
            assert travel[10]["room"] == state and travel[11]["room"]["supply"]["tick"] == 3 + ticks
            assert travel[-1]["room"] == state and travel[-1]["observation"] == note
            cold, ack, archive, close = run("acknowledge", "evidence", "close")
            assert cold["controls"] == 0 and ack["controls"] == close["controls"] == 1
            assert close["observation"] == note and archive["display"] == past
            assert close["spent"] == travel[6]["spent"] and close["room"] == state
            run("acknowledge", "spend", error="Ticket unavailable")
    assert total == 42
    print("42 event orderings preserved payout, evidence and one spend across three branches")


def supply(player, root):
    run, heads = driver(player, root, "supply")
    run("advance", "advance", "save", "fork=Depot", "advance", new=True)
    before = heads.read_bytes()
    first = run("archive")[-1]
    assert first["display"]["supply"]["tick"] == 2
    assert first["room"]["supply"]["tick"] == 3
    assert first["room"]["supply"]["stock"] == 2
    run("delete=1", error="Shipments")
    assert heads.read_bytes() == before
    for _ in range(2):
        rows = run("switch=1", "switch=2")
        assert [r["room"]["supply"]["tick"] for r in rows] == [3, 2, 3]
        assert [r["room"]["supply"]["stock"] for r in rows] == [2, 0, 2]
    full = run("advance", "advance", "advance")[-1]
    assert full["room"]["supply"]["stock"] == 5
    run("advance", error="All shipments")
    assert run("switch=1", "delete=2", "advance")[-1]["room"]["supply"]["stock"] == 2
    assert run()[0]["room"]["supply"]["tick"] == 3
    print("Pending shipments retained, independent clocks and deliveries, quota and retirement passed")


if __name__ == "__main__":
    player = Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/blockloom-runtime").resolve()
    with tempfile.TemporaryDirectory(prefix="bridge-") as directory:
        root = Path(directory)
        check(player, root / "bridge")
        disk_failures(player, root / "disk")
        evidence(player, root / "observation")
        occurrence(player, root / "occurrence")
        round_trips(player, root / "return")
        observed_moves(player, root / "decisions")
        supply(player, root / "supply")
        if "--interleavings" in sys.argv[2:]:
            interleavings(player, root / "orders")

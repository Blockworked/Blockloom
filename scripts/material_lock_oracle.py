"""Independent rational replay between the four process-test checkpoints."""
from copy import deepcopy
from fractions import Fraction
import json
from pathlib import Path
import sys
import zlib

CAPACITY = [10000, 10000, 2000, 1500, 1, 3200]
NAMES = ["left", "right", "bank", "apron", "lintel", "cistern"]


def snapshot(path):
    header, data = path.read_bytes().split(b"\n", 1)
    assert header.startswith(b"blockloom living world 1 ")
    assert int(header.split()[-1], 16) == zlib.crc32(data)
    return json.loads(zlib.decompress(data))


def flags(i, cell):
    # The lintel puts 200 units on the bank and wetting halves the limit.
    wet = i == 2 and cell["water"] >= 500
    hot = cell["heat"] >= (1250 if i == 2 else 1000)
    failed = i == 2 and 200 + cell["water"] > (650 if wet else 1300)
    return wet + 2 * hot + 4 * failed


def advance(field, heater, pump):
    old = field["cells"]
    water = [c["water"] for c in old]
    heat = [c["heat"] for c in old]
    level = [Fraction(w, c) for w, c in zip(water, CAPACITY, strict=True)]
    mask = flags(2, old[2])
    gates = [True, True, bool(mask & 4), bool(mask & 2) and pump]
    field["topology"] += gates != field["gates"]
    field["gates"] = gates
    field["tick"] += 1
    spent, filled = [0] * 6, [0] * 6
    for a, b, rate, enabled in zip([0, 1, 1, 1], [1, 2, 3, 5], [120, 120, 12, 3200], gates):
        if not enabled:
            continue
        if b != 5:
            proposal = (level[a] - level[b]) * min(CAPACITY[a], CAPACITY[b]) / 8
            if proposal < 0:
                a, b = b, a
            rate = min(rate, int(abs(proposal)))
        quantity = min(rate, old[a]["water"] - spent[a], CAPACITY[b] - old[b]["water"] - filled[b])
        parcel = int(Fraction(quantity, CAPACITY[a] + old[a]["water"]) * old[a]["heat"])
        spent[a] += quantity
        filled[b] += quantity
        water[a] -= quantity
        water[b] += quantity
        heat[a] -= parcel
        heat[b] += parcel
    exchange = 50 if heater else -min(25, heat[2])
    field["supplied"] += max(0, exchange)
    field["removed"] += max(0, -exchange)
    heat[2] += exchange
    assert sum(water) == 10000 and sum(heat) == field["supplied"] - field["removed"]
    field["events"] = []
    for i, c in enumerate(old):
        assert 0 <= water[i] <= CAPACITY[i] and heat[i] >= 0
        before = flags(i, c)
        c.update(water=water[i], heat=heat[i], open=i in (1, 2) or i == 3 and gates[2])
        after = flags(i, c)
        if before != after:
            c["changed"] = field["tick"]
            if after & 1 and c["first_wet"] is None:
                c["first_wet"] = field["tick"]
            field["events"].append(dict(cell=i, before=before, after=after))
    return filled[5]


def verify(copies):
    # Both terrain changes are already installed at the first observation.
    first = copies[0]
    field = deepcopy(first["state"]["materials"]["field"])
    spec = first["spec"]["materials"]
    assert [c["id"] for c in spec["cells"]] == NAMES
    assert [c["capacity"] for c in spec["cells"]] == CAPACITY
    assert field["topology"] == field["sites"] == 3
    assert field["cells"][2]["supported"] == 200 and field["supplied"] == field["removed"] == 0
    assert field["cells"][2]["first_wet"] == field["cells"][2]["changed"] > 0
    controls, charges, transitions, seen = {}, [], [], []
    for copy in copies:
        assert copy["spec"] == first["spec"]
        assert copy["participant"]["owner"] == first["participant"]["owner"]
        state = copy["state"]
        assert field["tick"] <= state["clock"] == state["tick"]
        history, = state["history"]
        assert history[:len(seen)] == seen
        for number, command in enumerate(history[len(seen):], len(seen) + 1):
            change, = command["changes"]
            key = state["tables"]["words"][change["field"]["field"]]
            stamp = command["tick"]
            assert command["event"]["number"] == number and command["by"] == {"command": "game"}
            actual = state["senders"]["game"]["receipts"][str(number)]
            assert actual["outcome"] == {"is": "done", "tick": stamp}
            assert actual["event"] == command["event"]
            assert stamp <= state["tick"] and (number == 1 or stamp >= field["tick"])
            controls.setdefault(stamp, []).append((key, change["field"]["value"]))
        seen = history
        active = {"game:heat": 0, "game:ballast": 0}
        for tick in sorted(controls):
            if tick < field["tick"]:
                active.update(controls[tick])
        while field["tick"] < state["tick"]:
            active.update(controls.get(field["tick"], ()))
            amount = advance(field, active["game:heat"], bool(active["game:ballast"]))
            if amount:
                charges.append([field["tick"], amount])
            if field["events"]:
                transitions.append([field["tick"], field["events"]])
        assert field == state["materials"]["field"], f"Different inventory at tick {field['tick']}"
        body, = json.loads(copy["participant"]["payload"])["assemblies"]
        receipt = body["tank"]["receipt"]
        assert charges == ([[receipt["command"]["field_tick"], receipt["stored"]]] if receipt else [])
    assert [item for tick in sorted(controls) for item in controls[tick]] == [
        ("game:valve", 1), ("game:heat", 1), ("game:ballast", 1),
        ("game:ballast", 0), ("game:heat", 0)]
    assert len(charges) == 1 and charges[0][1] == 3200
    return dict(from_tick=first["state"]["tick"], to_tick=field["tick"],
                loads=charges, transitions=transitions)


def replay(folder):
    stages = ("cold", "recovered", "loaded", "landed")
    copies = [snapshot(folder / f"{stage}.world") for stage in stages]
    result = verify(copies)
    # Same totals. Change one transfer, an event time or the accepted input order.
    for fault in ("water", "heat", "changed", "order"):
        bad = deepcopy(copies)
        state = bad[2]["state"]
        cells = state["materials"]["field"]["cells"]
        if fault == "order":
            state["history"][0][2:4] = reversed(state["history"][0][2:4])
        elif fault == "changed":
            cells[2][fault] += 1
        else:
            cells[2][fault] -= 1
            cells[0][fault] += 1
        try:
            verify(bad)
        except AssertionError:
            continue
        raise AssertionError(f"Undetected {fault} mutation")
    print(json.dumps(dict(replay=result, mutations_rejected=4)))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Disabled assertions: run without -O")
    replay(Path(sys.argv[1]))

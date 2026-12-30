#!/usr/bin/env python3
"""Replay a public two-seat arena tape independently from its saved checkpoint."""

import argparse
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import struct


WINDOW = 120
LINE_BYTES = 4001  # Includes the newline.
DATA_ERRORS = (ValueError, KeyError, TypeError, IndexError, struct.error, RecursionError)


def require(ok, phase):
    if not ok:
        raise ValueError(phase)


def fields(obj, names):
    require(isinstance(obj, dict) and obj.keys() == set(names.split()), "record fields")


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate JSON field")
    return result


def u64(value):
    require(type(value) is int, "integer encoding")
    return struct.pack("<Q", value)


def octets(values, size):
    require(isinstance(values, list) and len(values) == size
            and all(type(v) is int and 0 <= v <= 255 for v in values), "byte array")
    return bytes(values)


def digest(tag, *parts):
    h = hashlib.sha256(b"blockloom/cohort/v1\0")
    for data in (tag, *parts):
        h.update(u64(len(data)))
        h.update(data)
    return h.digest()


def xy(cell):
    fields(cell, "x y")
    return octets([cell["x"], cell["y"]], 2)


def pair_bytes(pair, tick, half):
    if not half:
        require(pair is None, "unexpected sluice")
        return b""
    fields(pair, "water filling topology changed first_wet")
    source, tank = pair["water"]
    fill, rev = pair["filling"], pair["topology"]
    changed, first = pair["changed"], pair["first_wet"]
    require(type(fill) is bool and all(type(n) is int for n in (source, tank, rev, changed))
            and min(source, tank) >= 0 and source + tank == 2 * half, "sluice inventory")
    # Both starts are off the pads. The first selection is return, then directions alternate.
    require(0 <= tick < 1 << 61 and 0 <= rev <= tick
            and (rev == 0) == (tick == 0) and fill == (rev > 0 and rev % 2 == 0)
            and tank <= max(0, tick - 1) and (tank if fill else source) > 0,
            "sluice direction")
    wet = tank >= half
    if first is None:
        require(not wet and changed == 0, "unexpected wetting")
    else:
        require(type(first) is int and half < first <= changed <= tick
                and (wet or first < changed), "sluice transition")
        edge = half if wet else half - 1
        require(abs(tank - edge) <= tick - changed and (changed < tick or fill == wet),
                "sluice transfer rate")
    return (struct.pack("<HH?", source, tank, fill) + u64(rev) + u64(changed)
            + u64((1 << 64) - 1 if first is None else first))


def state_bytes(s, half):
    fields(s, "tick position score dash star intermission round collector facing wait draw sluice")
    p, q = s["position"]
    a, b = s["facing"]
    collector = 255 if s["collector"] is None else s["collector"]
    require(all(type(n) is int for n in (s["round"], s["intermission"], collector, *a, *b))
            and len(a) == len(b) == 2 and all(abs(x) + abs(y) == 1 for x, y in (a, b)),
            "state encoding")
    return (u64(s["tick"]) + xy(p) + xy(q) + octets(s["score"], 2) + octets(s["dash"], 2)
            + xy(s["star"]) + struct.pack("<HIB4b", s["intermission"], s["round"], collector, *a, *b)
            + octets(s["wait"], 2) + u64(s["draw"]) + pair_bytes(s["sluice"], s["tick"], half))


def effect_bytes(cursor, effects):
    out = bytearray(struct.pack("<QQ", cursor, len(effects)))
    for event in effects:
        if event == "Restart":
            out.append(5)
            continue
        kind, body = next(iter(event.items()))
        if kind == "Sluice":
            out.extend([6, body["wet"]])
            continue
        out.extend([{"Cross": 1, "Collect": 2, "Win": 3, "Dash": 4}[kind], body["seat"]])
        for key in ("from", "to", "at"):
            if key in body:
                out.extend(xy(body[key]))
    return out


class Arena:
    def __init__(self, data):
        data = {"sluice_ticks": 0, **data}
        fields(data, "rows target cooperative seed gate_period sluice_ticks")
        self.rows = data["rows"]
        self.target = data["target"]
        self.coop = data["cooperative"]
        self.seed = u64(data["seed"])
        self.period = data["gate_period"]
        self.half = data["sluice_ticks"]
        require(type(self.coop) is bool and type(self.target) is int and 1 <= self.target <= 20
                and type(self.period) is int and 1 <= self.period <= 600
                and type(self.half) is int and 0 <= self.half <= 90, "arena settings")
        require(isinstance(self.rows, list) and 5 <= len(self.rows) <= 13
                and 5 <= len(self.rows[0]) <= 21
                and all(isinstance(row, str) and len(row) == len(self.rows[0]) and set(row) <= set("#.12*+=~|")
                        for row in self.rows), "arena rows")

        def cells(symbol):
            return [dict(x=x, y=y) for y, row in enumerate(self.rows)
                    for x, tile in enumerate(row) if tile == symbol]

        self.starts = []
        for symbol in "12":
            start, = cells(symbol)
            self.starts.append(start)
        self.stars = cells("*")
        require(len(self.stars) >= 2, "star cells")
        require(bool(cells("+")) == bool(cells("|")) and (not self.half or cells("+")),
                "pressure pads and barriers")
        self.tracks = [cells("="), cells("~")]
        for track in self.tracks:
            require(len(track) >= 2 and all(p == dict(x=track[0]["x"] + i, y=track[0]["y"])
                                            for i, p in enumerate(track)), "gate track")

    def spawn(self, draw, previous=None, occupied=()):
        pool = [cell for cell in self.stars if cell != previous]
        pool = [cell for cell in pool if cell not in occupied] or pool
        n = len(pool)
        for attempt in range(8):
            sample = digest(b"star", self.seed, u64(draw), bytes([attempt]))
            value = int.from_bytes(sample[:8], "little")
            if value >= (1 << 64) % n:
                return pool[value % n]
        raise ValueError("star selection")

    def start(self, tick=0, round_number=1, draw=0):
        pair = None
        if self.half:
            pair = dict(water=[self.half * 2, 0], filling=False, topology=0, changed=0, first_wet=None)
        return dict(tick=tick, position=self.starts.copy(), score=[0, 0], dash=[0, 0],
                    star=self.spawn(draw), intermission=0, round=round_number, collector=None,
                    facing=[[1, 0], [-1, 0]], wait=[0, 0], draw=draw + 1, sluice=pair)

    def gates(self, tick):
        positions = []
        for track in self.tracks:
            end = len(track) - 1
            phase = (tick // self.period) % (2 * end)
            positions.append(track[end - abs(phase - end)])
        return positions

    def tile(self, p):
        x, y = p["x"], p["y"]
        if 0 <= y < len(self.rows) and 0 <= x < len(self.rows[y]):
            return self.rows[y][x]
        return "#"

    def step(self, s, inputs):
        s["tick"] += 1
        effects = []
        opened = any(self.tile(p) == "+" for p in s["position"])
        pair = s["sluice"]
        if pair is not None:
            # Independent recurrence for the closed pair. Integrate before either runner moves.
            fill = opened and not s["intermission"]
            if s["tick"] == 1 or fill != pair["filling"]:
                pair["topology"] += 1
            pair["filling"] = fill
            previous = pair["water"][1]
            tank = min(2 * self.half, max(0, previous + (1 if fill else -1)))
            pair["water"] = [2 * self.half - tank, tank]
            opened = tank >= self.half
            if opened != (previous >= self.half):
                if opened and pair["first_wet"] is None:
                    pair["first_wet"] = s["tick"]
                pair["changed"] = s["tick"]
                effects.append({"Sluice": {"wet": opened}})
        if s["intermission"]:
            s["intermission"] -= 1
            if not s["intermission"]:
                s.update(self.start(s["tick"], s["round"] + 1, s["draw"]))
                s["sluice"] = pair
                effects.append("Restart")
            return effects

        old, gates = self.gates(s["tick"] - 1), self.gates(s["tick"])
        blocked = "#" if opened else "#|"

        def cross(seat, p):
            other = gates[1 - gates.index(p)]
            effects.append({"Cross": {"seat": seat, "from": p, "to": other}})
            return other

        awarded = False
        for seat, (dx, dy, dash) in enumerate(inputs):
            start = p = s["position"][seat]
            if p in gates and p not in old:
                p = cross(seat, p)
            for timer in ("wait", "dash"):
                s[timer][seat] = max(0, s[timer][seat] - 1)
            if dx or dy:
                s["facing"][seat] = [dx, dy]
            if dash and not s["dash"][seat]:
                steps = 3
                s["dash"][seat] = 90
                effects.append({"Dash": {"seat": seat}})
            else:
                steps = 1 if (dx or dy) and not s["wait"][seat] else 0
            if steps:
                s["wait"][seat] = 7
            vx, vy = s["facing"][seat]
            for _ in range(steps):
                dest = dict(x=p["x"] + vx, y=p["y"] + vy)
                if self.tile(dest) in blocked:
                    break
                p = cross(seat, dest) if dest in gates else dest
                if p == s["star"]:
                    break
            s["position"][seat] = p
            if awarded or p == start or p != s["star"] or s["collector"] not in (None, seat):
                continue
            awarded = True
            effects.append({"Collect": {"seat": seat, "at": p}})
            s["score"][seat] += 1
            if self.coop:
                s["collector"] = 1 - seat
            score = sum(s["score"]) if self.coop else s["score"][seat]
            if score == self.target:
                s["intermission"] = 180
                effects.append({"Win": {"seat": seat}})
            else:
                s["star"] = self.spawn(s["draw"], p, s["position"])
                s["draw"] += 1
        return effects


def lease_pair(lease):
    fields(lease, "term generation")
    require(all(type(n) is int for n in lease.values()), "lease encoding")
    return lease["term"], lease["generation"]


class Replay:
    def __init__(self, arena, header, offline):
        self.arena = arena
        self.term = None
        if offline:
            fields(header, "base anchor")
        else:
            fields(header, "base anchor term binding")
            self.term = header["term"]
        cp = header["base"]
        fields(cp, "manifest run lease high state event_cursor state_hash prefix")
        self.manifest = octets(cp["manifest"], 32)
        self.run = octets(cp["run"], 16)
        self.lease = lease_pair(cp["lease"])
        self.high = cp["high"]
        self.state = {"sluice": None, **cp["state"]}
        self.cursor = cp["event_cursor"]
        self.prefix = octets(cp["prefix"], 32)
        self.state_hash = self.hash_state()
        require(self.state_hash == octets(cp["state_hash"], 32), "checkpoint state")
        require(self.anchor() == octets(header["anchor"], 32), "checkpoint anchor")
        if not offline:
            binding = digest(b"host", self.anchor(), u64(self.term))
            require(binding == octets(header["binding"], 32) and self.term >= self.lease[0],
                    "host binding")
        if self.state["tick"] == 0:
            require(self.state == arena.start() and self.lease == (0, 0)
                    and self.high == [0, 0] and self.cursor == 0, "initial state")
            require(self.prefix == digest(b"origin", self.manifest, self.run, self.state_hash),
                    "initial prefix")
        else:
            require(min(self.lease) > 0, "checkpoint lease")
            s = self.state
            require(s["star"] in arena.stars and all(arena.tile(p) != "#" for p in s["position"])
                    and s["collector"] in (None, 0, 1) and 0 < s["round"] <= s["draw"]
                    and s["intermission"] <= 180 and max(s["wait"]) <= 7
                    and max(s["dash"]) <= 90, "checkpoint arena")

    def anchor(self):
        return digest(b"checkpoint", self.state_hash, self.prefix)

    def hash_state(self):
        a, b = self.high
        term, generation = self.lease
        return digest(b"state", self.manifest, self.run, u64(term), u64(generation),
                      u64(a), u64(b), state_bytes(self.state, self.arena.half), u64(self.cursor))

    def commands(self, row):
        lease = lease_pair(row["lease"])
        require(min(lease) > 0 and lease >= self.lease
                and (self.term is None or lease[0] <= self.term), "lease")
        self.lease = lease
        writer = u64(lease[0]) + u64(lease[1])
        raw = bytearray(self.run + writer + u64(row["tick"]))
        inputs = [(0, 0, False)] * 2
        require(isinstance(row["accepted"], list) and len(row["accepted"]) == 2, "seat count")
        for seat, cmd in enumerate(row["accepted"]):
            raw.append(cmd is not None)
            if cmd is None:
                continue
            fields(cmd, "run seat sequence lease observed input")
            seq, seen = cmd["sequence"], cmd["observed"]
            require(octets(cmd["run"], 16) == self.run and lease_pair(cmd["lease"]) == lease
                    and type(cmd["seat"]) is int and cmd["seat"] == seat, "command identity")
            require(1 <= seq - self.high[seat] <= WINDOW
                    and 0 <= self.state["tick"] - seen < WINDOW, "command window")
            self.high[seat] = seq
            action = cmd["input"]
            fields(action, "dx dy dash")
            dx, dy, dash = action["dx"], action["dy"], action["dash"]
            require(type(dx) is int and type(dy) is int and abs(dx) + abs(dy) <= 1
                    and type(dash) is bool, "command input")
            inputs[seat] = dx, dy, dash
            raw.extend(self.run + bytes([seat]) + u64(seq) + writer + u64(seen)
                       + struct.pack("<bb?", dx, dy, dash))
        return inputs, raw

    def advance(self, row):
        fields(row, "run lease tick accepted events_before effects state_hash prefix")
        require(octets(row["run"], 16) == self.run and row["tick"] == self.state["tick"] + 1
                and u64(row["events_before"]) == u64(self.cursor), "receipt continuity")
        inputs, raw = self.commands(row)
        effects = self.arena.step(self.state, inputs)
        require(json.dumps(effects, sort_keys=True) == json.dumps(row["effects"], sort_keys=True),
                "ordered effects")
        encoded = effect_bytes(self.cursor, effects)
        self.cursor += len(effects)
        self.state_hash = self.hash_state()
        require(self.state_hash == octets(row["state_hash"], 32), "state")
        self.prefix = digest(b"prefix", self.manifest, self.prefix, raw, self.state_hash, encoded)
        require(self.prefix == octets(row["prefix"], 32), "prefix")


def record(line):
    require(line.endswith(b"\n") and len(line) <= LINE_BYTES, "record length or newline")
    return json.loads(line.decode("utf-8"), object_pairs_hook=unique)


def inspect_row(replay, row, before):
    return {
        "run": replay.run.hex(),
        "lease": row["lease"],
        "accepted_tick": row["tick"],
        "slots": [
            {"ordinal": seat, "neutral": True} if cmd is None else {
                "ordinal": seat, "sequence": cmd["sequence"], "observed": cmd["observed"],
                "input": cmd["input"],
            }
            for seat, cmd in enumerate(row["accepted"])
        ],
        "before": before,
        "after": deepcopy(replay.state),
        "occurrences": [
            {"number": row["events_before"] + i, "effect": effect}
            for i, effect in enumerate(row["effects"], 1)
        ],
        "state_hash": replay.state_hash.hex(),
        "prefix": replay.prefix.hex(),
    }


def check(project, session, inspect=None):
    offline = project.is_file()
    index = project if offline else project / "project.blockloom"
    data = json.loads(index.read_text(encoding="utf-8"), object_pairs_hook=unique)
    arena = Arena(data if offline else data["multiplayer"]["cohort"]["arena"])
    tick = 0
    detail = None
    try:
        with (session / "match.tape").open("rb") as tape:
            header = record(tape.readline(LINE_BYTES + 1))
            start = header["base"]["state"]["tick"]
            require(type(start) is int and 0 <= start < 1 << 64, "checkpoint tick")
            tick = start
            replay = Replay(arena, header, offline)
            cursor = replay.cursor
            while line := tape.readline(LINE_BYTES + 1):
                tick += 1
                require(tick - start <= (600 if offline else 2 * WINDOW), "receipt limit")
                row = record(line)
                if tick == inspect:
                    before = deepcopy(replay.state)
                replay.advance(row)
                if tick == inspect:
                    detail = inspect_row(replay, row, before)
        if not offline:
            head = session / "match.head"
            require(head.is_file(), "missing final checkpoint anchor")
            with head.open("rb") as stream:
                require(stream.read(33) == replay.anchor(), "final checkpoint anchor")
    except DATA_ERRORS as error:
        raise SystemExit(f"Arena tick {tick} differs in {error}: compare the project and accepted tape") from None
    if inspect is not None:
        if detail is None:
            if tick == start:
                raise SystemExit("No retained receipts: play at least one tick before inspecting")
            raise SystemExit(f"Tick {inspect} is outside the tape: choose {start + 1} through {tick}")
        print(json.dumps(detail, indent=2))
        return
    print(f"Verified {tick - start} receipts from checkpoint {start} through tick {tick}, "
          f"{replay.cursor - cursor} ordered effects, prefix {replay.prefix.hex()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path, help="project folder or offline arena JSON file")
    parser.add_argument("session", type=Path, help="folder containing match.tape")
    parser.add_argument("--tick", type=int, help="show one accepted tick after verifying the whole tape")
    args = parser.parse_args()
    try:
        check(args.project, args.session, args.tick)
    except (OSError, *DATA_ERRORS) as error:
        parser.error(f"Could not read arena ({error}): supply a matching project and session")


if __name__ == "__main__":
    main()

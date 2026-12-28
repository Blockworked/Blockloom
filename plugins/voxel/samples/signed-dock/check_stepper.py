#!/usr/bin/env python3
"""Check a five-body walker's cells, travel and parked drives in a Signed dock save."""

import argparse
import hashlib
from itertools import product
import json
import math
from pathlib import Path

from check_arch import material
from check_lift import expect


def rotate(body, vector):
    x, y, z, w = body["rotation"]
    a, b, c = vector
    dx, dy, dz = 2 * (y*c - z*b), 2 * (z*a - x*c), 2 * (x*b - y*a)
    return [a + w*dx + y*dz - z*dy, b + w*dy + z*dx - x*dz, c + w*dz + x*dy - y*dx]


def socket(member, name):
    pin, = [s for s in member["sockets"] if s["name"] == name]
    point = [a + b for a, b in zip(member["position"], rotate(member, pin["anchor"]))]
    return point, rotate(member, pin["axis"])


def travel(members, joint):
    a, b = [members[joint[end] - 1] for end in ("a", "b")]
    start, axis = socket(a, joint["socket_a"])
    finish, other = socket(b, joint["socket_b"])
    delta = [x - y for x, y in zip(start, finish)]
    position = sum(x * y for x, y in zip(other, delta))
    error = math.dist(delta, [x * position for x in other])
    if not (error < 0.05 and math.dist(axis, other) < 0.03
            and joint["limit_min"] - 0.02 <= position <= joint["limit_max"] + 0.02):
        raise ValueError(f"Misaligned {joint['name']} at {position} with gap {error}: check the sockets")
    return round(position, 4)


def cells(member, size, block):
    grid = member["grid"]
    expect("member size", grid["size"], size)
    for at in product(*map(range, size)):
        expect(f"{member['label']} {at}", material(grid, at), block(*at))


def check(world, args):
    expect("save slot", world["settings"]["save_slot"], "stepper")
    if args.leases is not None:
        expect("next lease", world.get("next_lease", 1), args.leases + 1)
    members = world["assemblies"]
    joints = world["joints"]
    expect("body count", len(members), 5)
    expect("drive count", len(joints), 4)
    names = ["chassis", "travel_a", "rise_a", "travel_b", "rise_b"]
    for i, member in enumerate(members):
        expect("member", [member[k] for k in ("id", "label", "authority", "incarnation")],
               [i + 1, names[i], "dynamic", 2])
        if not all(math.isfinite(v) for k in ("position", "rotation", "velocity", "angular_velocity")
                   for v in member[k]):
            raise ValueError("Non-finite pose: inspect the saved bodies")
    cells(members[0], [7, 1, 3], lambda x, y, z: 5)
    for i, shaft in [(1, 3), (3, 7)]:
        cells(members[i], [3, 2, 3], lambda x, y, z: 1)
        cells(members[i+1], [11, 3, 7], lambda x, y, z:
              5 if y == 0 and z in (0, 6) else
              1 if x == shaft and (y == 2 or y == 1 and z in (0, 6)) else 0)
    seat, = members[0]["seats"]
    expect("driver", [seat[k] for k in ("cell", "joint", "links")], [[3, 0, 1], 1, [2, 3, 4]])
    for i, joint in enumerate(joints, 1):
        expect("slider", [joint[k] for k in ("id", "kind", "name", "a", "b", "enabled", "limit_enabled")],
               [i, "slider", names[i], i+1, 1 if i % 2 else i, True, True])
        expect("parked drive", [joint["motor"][k] for k in ("mode", "target")], ["off", 0])
        lo, hi = [(-0.9, 0.9), (-0.25, 0.7), (-0.025, 0.025), (-0.25, 0.7)][i - 1]
        if abs(joint["limit_min"] - lo) > 1e-6 or abs(joint["limit_max"] - hi) > 1e-6:
            raise ValueError(f"Unexpected travel on {joint['name']}: check the slider limits")
    for x, z in product(range(23), range(9)):
        gap = args.cut and z in (1, 2, 3, 7, 8)
        expect(f"floor {x} {z}", material(world["grid"], [x, 0, z]), 0 if gap else 1)
        for y in range(1, 7):
            wall = args.wall and x == 11 and y <= 2 and z in (0, 6)
            expect(f"workshop {x} {y} {z}", material(world["grid"], [x, y, z]), 7 if wall else 0)
    distance = members[0]["position"][0] - 5.5
    if not args.minimum <= distance <= args.maximum:
        raise ValueError(f"Unexpected displacement {distance:.3f}: check the controls and saved pose")
    return {"distance": round(distance, 4), "travel": [travel(members, j) for j in joints]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("--wall", action="store_true", help="Expect the front stop")
    parser.add_argument("--cut", action="store_true", help="Expect the two floor cuts")
    parser.add_argument("--leases", type=int)
    parser.add_argument("--minimum", type=float, default=-math.inf)
    parser.add_argument("--maximum", type=float, default=math.inf)
    args = parser.parse_args()
    data = args.checkpoint.read_bytes()
    print(check(json.loads(data), args), hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()

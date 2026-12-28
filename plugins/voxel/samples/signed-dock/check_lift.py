#!/usr/bin/env python3
"""Verify a Signed dock lift checkpoint after a build, stop, edit or ride."""

import argparse
import hashlib
import json
import math
from pathlib import Path

from check_arch import material


def expect(what, actual, expected):
    if actual != expected:
        raise ValueError(f"Unexpected {what} ({actual}): expected {expected}")


def anchor(body):
    """World point of the socket after rotating its local anchor."""
    x, y, z, w = body["rotation"]
    a, b, c = body["sockets"][0]["anchor"]
    dx, dy, dz = 2 * (y*c - z*b), 2 * (z*a - x*c), 2 * (x*b - y*a)
    return [body["position"][0] + a + w*dx + y*dz - z*dy,
            body["position"][1] + b + w*dy + z*dx - x*dz,
            body["position"][2] + c + w*dz + x*dy - y*dx]


def check(world, args):
    expect("save slot", world["settings"]["save_slot"], "crew" if args.crew else "lift")
    if args.crew:
        row = [material(world["grid"], [x, 1, 1]) for x in (-1, 0, 1)]
        expect("shared placement", row, {"empty": [0, 0, 0], "2": [7, 41, 0], "3": [0, 47, 7]}[args.crew])
    if args.leases is not None:
        expect("next pilot lease", world.get("next_lease", 1), args.leases + 1)
    expect("members", len(world["assemblies"]), 2)
    expect("joints", len(world["joints"]), 1)
    base, deck = world["assemblies"]
    hinge = world["joints"][0]
    expect("hinge", [hinge[k] for k in ["name", "id", "kind", "a", "socket_a", "b", "socket_b"]],
           ["lift", 1, "hinge", 2, "pin", 1, "base"])
    expect("limits", [hinge[k] for k in ["enabled", "limit_enabled", "limit_min", "limit_max"]],
           [True, True, 0, 45])
    for member, identity, socket, cell, dx, block in [
        (base, [1, "chassis", "kinematic", 1], "base", 3, 2, 1),
        (deck, [2, "deck", "dynamic", 2], "pin", 0, -2, 5),
    ]:
        expect("body", [member[k] for k in ["id", "label", "authority", "incarnation"]], identity)
        expect("shape revision", member["shape_revision"], 3 if args.edited and member is deck else 2)
        expect("size", member["grid"]["size"], [4, 1, 4])
        expect("pivot", member["pivot"], [2, 0, 2])
        expect("sockets", len(member["sockets"]), 1)
        pin = member["sockets"][0]
        expect("socket", [pin[k] for k in ["name", "cell", "axis", "anchor"]],
               [socket, [cell, 0, 2], [0, 0, 1], [dx, 0.5, 0.5]])
        for z in range(4):
            for x in range(4):
                source = [x - (4 if member is base else 0), 2, z - 4]
                expect(f"former terrain at {source}", material(world["grid"], source), 0)
                corner = args.edited and member is deck and (x, z) == (0, 0)
                expect(f"{socket} {x} 0 {z}", material(member["grid"], [x, 0, z]),
                       40 if corner else block)
    expect("driver seats", len(deck["seats"]), 1)
    seat = deck["seats"][0]
    expect("pilot binding", [seat[k] for k in ["name", "cell", "joint", "speed"]],
           ["driver", [1, 0, 3], 1, 36])
    expect("stop", material(world["grid"], [3, 4, -3]), 0 if args.clear else 7)
    if args.retired:
        expect("save format", world["version"], 10)
        if world.get("next_lease", 0) < 2:
            raise ValueError("No retired pilot lease: mount the seat first")
        expect("parked motor", [hinge["motor"][k] for k in ["mode", "target"]], ["off", 0])
    gap = math.dist(anchor(base), anchor(deck))
    x, y, z, w = deck["rotation"]
    angle = math.degrees(math.atan2(2 * (w*z + x*y), 1 - 2 * (y*y + z*z)))
    if args.pose == "moving" and not abs(deck["angular_velocity"][2]) > 0.05:
        raise ValueError("Deck is still: sample the checkpoint during a drive")
    low, high = {"level": (-2, 2), "blocked": (10, 21), "raised": (42, 47),
                 "moving": (2, 43)}[args.pose]
    if not low <= angle <= high or not gap <= 0.05:
        raise ValueError(f"Angle {angle:.2f} degrees, socket gap {gap:.4f} m: check the {args.pose} pose")
    return f"{angle:.2f} degrees, socket gap {gap:.4f} m"


def check_resume(before, after):
    """Compare parked checkpoints, allowing solver roundoff on the deck's orientation."""
    def stable(state):
        base, deck = state["assemblies"]
        deck = dict(deck)
        rotation = deck.pop("rotation")
        payload = dict(state, assemblies=[base, deck])
        return json.dumps(payload, sort_keys=True, separators=(",", ":"), allow_nan=False).encode(), rotation

    old, a = stable(before)
    new, b = stable(after)
    if old != new:
        raise ValueError("Lift payload changed: compare the parked checkpoints before playing")
    drift = min(math.dist(a, b), math.dist(a, [-v for v in b]))
    if not drift <= 1e-6:
        raise ValueError(f"Lift rotation changed by {drift}: let the deck settle before saving")
    print("Parked payload", hashlib.sha256(new).hexdigest(), f"quaternion drift {drift:.3g}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("pose", choices=["level", "blocked", "raised", "moving"])
    parser.add_argument("--clear", action="store_true", help="Expect the stop removed")
    parser.add_argument("--edited", action="store_true", help="Expect the corner board")
    parser.add_argument("--retired", action="store_true", help="Expect a parked pilot drive")
    parser.add_argument("--crew", choices=["empty", "2", "3"], help="Check the LAN slot and the winning guest")
    parser.add_argument("--leases", type=int, help="Check the number of driver leases issued since creation")
    parser.add_argument("--resume-from", type=Path, help="Compare with the parked checkpoint from before a restart")
    args = parser.parse_args()
    data = args.checkpoint.read_bytes()
    world = json.loads(data)
    print(args.pose, check(world, args), hashlib.sha256(data).hexdigest())
    if args.resume_from:
        if args.pose != "level" or not args.retired:
            parser.error("Resume check needs a parked deck: use level and --retired")
        before = json.loads(args.resume_from.read_bytes())
        check(before, args)
        check_resume(before, world)


if __name__ == "__main__":
    main()

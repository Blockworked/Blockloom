#!/usr/bin/env python3
"""Check signed dock flights from a first-person mesh trace."""

import argparse
import json
from pathlib import Path

PLUGIN = "com.blockworked.voxel"


def arch(meshes):
    names = {name for plugin, name in meshes["names"] if plugin == PLUGIN}

    def visible(prefix):
        return any(name == prefix or name.startswith(prefix + "/") for name in names)

    return [kind for kind, found in (
        ("near", visible("chunk/0/0/-1")),
        ("cover", [PLUGIN, "section/0/0/-1"] in meshes["cover"]),
        ("far", visible("visual/chunk/0/0/-1")),
    ) if found]


def check(lines):
    runs = []
    peak = {}
    straight = diagonal = False
    for frame, line in enumerate(lines, 1):
        row = json.loads(line)
        meshes = row.get("meshes")
        layers = arch(meshes) if meshes else []
        if not runs and not layers:
            continue
        if len(layers) != 1:
            raise ValueError(f"Frame {frame} at {row['seconds']:.4f}s shows {layers}: check the arch handoff")
        if not runs or runs[-1][0] != layers[0]:
            runs.append([layers[0], 0])
        runs[-1][1] += 1
        x, _, z = row["cameras"][0]["position"]
        straight |= z > 105 and abs(x) < 1
        diagonal |= x > 44 and z < 55
        metrics = row["metrics"]
        for key in ("requested_pages", "resident_pages", "far_queue", "far_bytes"):
            value = metrics[f"plugins/{PLUGIN}/{key}"]
            peak[key] = max(peak.get(key, 0), int(value))
    if not straight or not diagonal or abs(x + 0.5) > 0.05 or abs(z - 6.5) > 0.05:
        raise ValueError("Incomplete flight: face forward at spawn, press F once and let the player land")
    if [name for name, _ in runs] != ["near", "cover", "far", "cover", "near"]:
        raise ValueError(f"Unexpected arch transitions {runs}: use the first-person --survey dock with --far 6")
    display = meshes["handoffs"][PLUGIN]
    if any(display[key] for key in ("pending", "bypassed", "timed_out", "cancelled")):
        raise ValueError(f"Unfinished or dropped handoff {display}: check uploads and budgets")
    if peak["resident_pages"] > 9 or peak["requested_pages"] > 9:
        raise ValueError(f"Extra simulation pages {peak}: use a single player and radius one")
    if row["collision"]["pending"] or not row["motors"][0]["grounded"]:
        raise ValueError("Landing still pending: record through the end of the flight")
    return {"frames": frame, "arch": runs, "peak": peak, "display": display}


def check_deck(lines):
    hidden = {"horizontal": 0, "vertical": 0}
    returned = set()
    peak = 0
    reach = None
    for frame, line in enumerate(lines, 1):
        row = json.loads(line)
        if not row.get("meshes") or not row["cameras"]:
            continue
        x, y, z = row["cameras"][0]["position"]
        if z < 14 and y < 14:
            continue
        metrics = row["metrics"]
        reach = metrics[f"plugins/{PLUGIN}/visual_chunks"]
        if reach not in (0, 256):
            raise ValueError("Unexpected visual distance: use --far 0 or --far 256")
        peak = max(peak, int(metrics[f"plugins/{PLUGIN}/resident_pages"]))
        meshes = row["meshes"]
        names = {name for plugin, name in meshes["names"] if plugin == PLUGIN}
        floor = [PLUGIN, "section/0/0/0"] in meshes["cover"] or any(
            name == root or name.startswith(root + "/")
            for name in names for root in ("chunk/0/0/0", "visual/chunk/0/0/0")
        )
        deck = "assembly/1" in names
        if not floor and (deck or reach):
            raise ValueError(f"Dock missing on frame {frame}: check the floor before showing the deck")
        axis = "vertical" if y > 20 else "horizontal"
        if y > 100 or z > 100:
            if deck or floor != bool(reach) or metrics[f"plugins/{PLUGIN}/hidden_bodies"] != 1:
                raise ValueError(f"Unexpected far view on frame {frame}: check the pilot and pixel threshold")
            hidden[axis] += 1
        if hidden[axis] and deck and floor and max(abs(x), y, z) < 30:
            returned.add(axis)
    if not all(hidden.values()) or set(hidden) != returned:
        raise ValueError("Missing deck trip: lift a deck with G, then fly F and V from the dock")
    if peak > 9 or row["collision"]["pending"] or not row["motors"][0]["grounded"]:
        raise ValueError("Unexpected pages or landing: use one player at radius one and wait for landing")
    return {"frames": frame, "visual_chunks": reach, "hidden_at_distance": hidden, "resident_pages": peak}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--deck", action="store_true", help="check the deck on both flights")
    args = parser.parse_args()
    try:
        with args.trace.open() as trace:
            print(json.dumps(check_deck(trace) if args.deck else check(trace), indent=2))
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        parser.error(f"Cannot verify this flight ({error}): supply a complete mesh trace from the exported dock")

#!/usr/bin/env python3
"""Check the arch on one first-person horizontal flight in the signed dock."""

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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    try:
        with args.trace.open() as trace:
            print(json.dumps(check(trace), indent=2))
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        parser.error(f"Cannot verify this flight ({error}): supply a complete mesh trace from the exported dock")

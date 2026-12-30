#!/usr/bin/env python3
"""Verify a Signed dock --support route captured with BLOCKLOOM_PROFILE_MESHES."""

import argparse
import json
import math
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def frames(path):
    with path.open() as f:
        for line in f:
            row = json.loads(line)
            if not row.get("motors") or not row.get("cameras"):
                continue
            player, = row["motors"]
            camera, = row["cameras"]
            if player["fixed"] is None:
                continue
            revision = row["metrics"].get("plugins/com.blockworked.voxel/cell_revision")
            require(revision is not None, "Missing cell revision: enable the VOXEL mesh trace")
            yield {
                "time": row["seconds"], "tick": row["tick"], "revision": int(revision),
                "frame": row["frame_ms"], "fixed": row["fixed_ms"],
                "y": player["fixed"][1], "z": player["fixed"][2],
                "draw": player["draw"][1], "eye": camera["position"][1],
                "vy": player["velocity"][1], "vz": player["velocity"][2],
                "ground": player["grounded"], "pending": row["collision"]["pending"],
            }


def drawn(rows, label):
    require(all(abs(r["draw"] - r["y"]) < 0.01 for r in rows),
            f"Drawn capsule left the fixed height during {label}: check the render pose")


def supported(rows, label):
    require(all(r["ground"] and abs(r["vy"]) < 0.001 for r in rows),
            f"Unexpected loss of support: inspect {label}")
    spans = {k: max(r[k] for r in rows) - min(r[k] for r in rows) for k in ("y", "draw", "eye")}
    require(all(abs(r["y"] - 6.08) < 0.006 for r in rows),
            f"Capsule left the deck: inspect {label}")
    require(max(spans.values()) < 0.01, f"Height changed during {label}: inspect {spans}")
    drawn(rows, label)
    return {k: round(v, 6) for k, v in spans.items()}


def drop(rows, moving):
    start = rows[0]
    require(start["ground"] and abs(start["y"] - 6.08) < 0.006,
            "Off the block before the cut: return to the start and let the capsule settle")
    require((start["vz"] < -0.1) == moving, "Unexpected movement at the cut: check H and Up")
    airborne = next((i for i, r in enumerate(rows) if not r["ground"]), None)
    require(airborne is not None, "No fall: check that H removed the isolated floor block")
    landing = next((i for i in range(airborne, len(rows)) if rows[i]["ground"]), None)
    require(landing is not None and abs(rows[landing]["y"] - 2.08) < 0.04,
            "Did not reach the lower floor: check the X clearance and movement speed")
    settled = [r for r in rows[landing + 1:] if r["tick"] > rows[landing]["tick"]]
    require(settled, "Missing samples after landing: wait after the fall")
    require(all(r["ground"] and abs(r["y"] - 2.08) < 0.04 for r in settled),
            "Left the lower floor after landing: wait for the capsule to settle")
    drawn(settled, "landing")
    first = rows[airborne]
    require((abs(first["vz"]) > 0.1) == moving, "Wrong departure speed: check the Up input")
    require(first["tick"] - start["tick"] <= 6 and first["pending"] == 0,
            "Delayed departure: inspect the collision replacement")
    # Frame samples can skip a fixed tick or show one twice.
    for row in rows[airborne:landing]:
        steps = round(-row["vy"] * 60 / 9.81)
        fall = steps * (steps + 1) / 2 * 9.81 / 3600
        require(steps > 0 and abs(start["y"] - row["y"] - fall) < 0.006,
                f"Unexpected gravity step: inspect tick {row['tick']}")
    return {"ticks_to_air": first["tick"] - start["tick"],
            "first_drop": round(start["y"] - first["y"], 6),
            "speed": round(first["vz"], 3), "landing": round(rows[landing]["y"], 5)}


def timing(rows):
    result = {}
    for metric in ("frame", "fixed"):
        values = sorted(r[metric] for r in rows if r[metric] is not None)
        require(values, "Missing timings: collect the mesh profile while playing")
        result[metric] = [round(values[math.ceil(len(values) * q) - 1], 3) for q in (0.95, 0.99)]
    return result


def check(rows):
    idx = [i for i in range(1, len(rows)) if rows[i]["revision"] != rows[i - 1]["revision"]]
    changes = [rows[i]["revision"] - rows[i - 1]["revision"] for i in idx]
    require(changes == [1] * 14 + [23, 1, 1, 1],
            f"Unexpected changes {changes}: follow the support test in the sample README")
    standing = rows[idx[0] - 1:idx[7] + 5]
    walking = rows[idx[8] - 1:idx[11] + 5]
    require(all(abs(r["vz"]) < 0.001 for r in standing), "Moving at the start: release W")
    require(all(rows[i]["vz"] < -0.1 for i in idx[8:12]), "Not walking: hold W during cuts")
    wall = rows[idx[11]:idx[12]]
    require(-4.47 < min(r["z"] for r in wall) < -4.37,
            "Missed the wall: keep walking straight after the second set of cuts")
    require(6.85 < max(r["y"] for r in wall) < 6.96,
            "Missed the ceiling: jump once against the wall")
    rim = rows[idx[12]:idx[13]]
    require(5.74 < min(r["y"] for r in rim) < 5.88 and rim[-1]["ground"],
            "Expected a catch on the rim: press H alone before X")
    on_block = rows[idx[14]:idx[15]]
    require(all(r["ground"] and abs(r["y"] - 6.08) < 0.01 for r in on_block),
            "Centre support lost: wait at the start before pressing X")
    drawn(on_block, "the cleared-block wait")
    return {
        "standing": supported(standing, "standing cuts"),
        "walking": supported(walking, "walking cuts"),
        "still_fall": drop(rows[idx[15]:idx[16]], False),
        "moving_fall": drop(rows[idx[17]:], True),
        "rim": round(rim[-1]["y"], 5),
        "p95_p99_ms": timing(rows[idx[0]:idx[-1] + 60]),
    }


def approach(rows):
    start = next((r["time"] for r in rows if r["vz"] < -0.1), None)
    require(start is not None, "Missing walk: hold W up to the wall")
    window = [r for r in rows if start - 3.7 <= r["time"] < start + 2.55]
    require(window[-1]["time"] - window[0]["time"] > 6.1,
            "Short approach: wait at spawn and hold W up to the wall")
    require(min(r["z"] for r in window) < -4, "Short walk: continue to the wall")
    return timing(window)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profiles", type=Path, nargs="+")
    parser.add_argument("--control", type=Path, help="Same walk and timing without edits")
    args = parser.parse_args()
    if args.control:
        baseline = list(frames(args.control))
        require(len({r["revision"] for r in baseline}) == 1,
                "Edited control: repeat the route on a fresh run without the edits")
        print(args.control.name, "approach p95 and p99 (ms)", json.dumps(approach(baseline)))
    for path in args.profiles:
        rows = list(frames(path))
        print(path.name, json.dumps(check(rows)))
        if args.control:
            print(path.name, "approach p95 and p99 (ms)", json.dumps(approach(rows)))


if __name__ == "__main__":
    main()

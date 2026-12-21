#!/usr/bin/env python3
"""Recheck a complete study 092 presentation matrix using its saved logs and captures."""

import argparse
from collections import Counter
import json
from pathlib import Path

from presentation import ROUTES, report


def check_run(path, view, route, deck):
    data = json.loads(path.read_text())
    rows = data["pulses"]
    expected = {"deck": 7} if deck else {"move": 200, "walk": 7, "jump": 7}
    if Counter(p["kind"] for p in rows) != expected:
        raise ValueError(f"Incomplete run in {path}")
    log = path.with_suffix(".log")
    replay = [row.copy() for row in rows]
    result = report(log, replay)
    if rows != replay:
        raise ValueError(f"Saved input timings disagree with {log}")
    if result.get("editor", "desktop") != view:
        raise ValueError(f"Wrong presentation path in {log}")
    if any(data["summary"].get(k) != v for k, v in result.items()):
        raise ValueError(f"Summary disagrees with the trace in {path}")
    for p in rows:
        if (p["kind"] in ("jump", "deck")) != (p["key"] == "space"):
            raise ValueError(f"Wrong key for {p['kind']} in {path}")
        x, y = p["baseline"]
        sign = -1 if p["key"] == "a" else 1
        first = next((s for s in p["samples"] if
                      (s[2] - y if p["key"] == "space" else (s[1] - x) * sign) >= 1), None)
        if not first or (first[0], first[3]) != (p["visible"], p["presented"]):
            raise ValueError(f"First changed capture disagrees at {p['start']} in {path}")
        if not (p["start"] <= p["keyboard"] <= p["draw"] <= p["submit"]
                <= p["presented"] <= p["visible"] <= p["release"]):
            raise ValueError(f"Inconsistent event times at {p['start']} in {path}")
    network = route in ("lan", "shaped", "loss")
    if ("rtt_ms" in result) != network:
        raise ValueError(f"Unexpected peer measurements in {path}")
    if network and any(result[k]["frames"][1] != 1 for k in expected if k != "walk"):
        raise ValueError(f"Guest first motion missed the first update at p95 in {path}")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("view", choices=("desktop", "native", "mjpeg"))
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    results = {}
    for route in ROUTES:
        flat = check_run(args.folder / f"{route}.json", args.view, route, False)
        deck = check_run(args.folder / f"{route}-deck.json", args.view, route, True)
        results[route] = flat
        print(route, "RTT", flat.get("rtt_ms"), "move", flat["move"]["presented_ms"],
              "jump", flat["jump"]["presented_ms"], "deck", deck["deck"]["presented_ms"],
              "changes/s", flat["walk"]["observed_per_s"])
    if results["solo"]["move"]["frames"][1] > results["direct"]["move"]["frames"][1]:
        raise ValueError("Integrated solo took extra updates at p95")
    rtts = [results[r]["rtt_ms"][0] for r in ("lan", "shaped", "loss")]
    if not rtts[0] < rtts[1] < rtts[2]:
        raise ValueError(f"Check the loopback, delayed and lossy routes: measured RTTs {rtts}")


if __name__ == "__main__":
    main()

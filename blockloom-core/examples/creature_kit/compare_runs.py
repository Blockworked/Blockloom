#!/usr/bin/env python3
"""Compare independent process runs, excluding durations and an optional extra offline draw."""
import argparse
import csv
from hashlib import sha256
import json
from pathlib import Path


def read(path):
    with path.open(newline="") as stream:
        for row in csv.DictReader(stream):
            yield {key: value for key, value in row.items()
                   if key != "replay" and not key.endswith(("_us", "_ms"))}


def compare(first, second):
    rows = list(read(first))
    if not rows:
        raise ValueError(f"No cases in {first}: run the full sweep")
    launches = tests = 0
    for i, (a, b) in enumerate(zip(rows, read(second), strict=True), 2):
        changed = {k for k in a.keys() | b.keys() if a.get(k) != b.get(k)}
        if changed:
            raise ValueError(f"{second}:{i}: inspect {a['form']} {a['sample']} {sorted(changed)}")
        if a["encounter"] == "not admitted":
            if not a["reason"] or a["ticks"]:
                raise ValueError(f"Incorrect rejection accounting on line {i}")
            continue
        if a["encounter"] != "completed" or not a["ticks"]:
            raise ValueError(f"No completed native run on line {i}")
        times = [int(t) for t in a["ticks"].split("/")]
        if min(times) <= 0:
            raise ValueError(f"No movement ticks on line {i}")
        launches += 1
        tests += len(times)
    canonical = json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()
    return dict(rows=len(rows), native_launches=launches, native_checks=tests,
                rejected=len(rows)-launches, compared_sha256=sha256(canonical).hexdigest())


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("first", type=Path)
    p.add_argument("second", type=Path)
    opts = p.parse_args()
    print(json.dumps(compare(opts.first, opts.second), indent=2))

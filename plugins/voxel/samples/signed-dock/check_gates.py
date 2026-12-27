#!/usr/bin/env python3
"""Check the Signed dock gate preview, pinned recipe and exact player edits."""

import argparse
import hashlib
import json
from pathlib import Path

STAMP = "assets/stamps/gate.blockstamp"
GATE = [
    [1, 0, 0, 0, 1],
    [5, 0, 0, 0, 5],
    [5, 0, 0, 0, 5],
    [41, 5, 5, 5, 43],
    [7, 47, 7, 45, 7],
]
WALL = [[2] * 5] * 4 + [[7] * 5]


def expect(name, actual, target):
    if actual != target:
        raise ValueError(f"Unexpected {name} {actual!r}: expected {target!r}")


def check_preview(preview):
    expect("slice origin", preview["origin"], [-4, 6, -4])
    expect("slice size", (preview["width"], preview["height"]), (13, 7))
    rows = [[3] * 13] + [[0] + a + [0] + b + [0] for a, b in zip(GATE, WALL)] + [[0] * 13]
    expect("slice blocks", preview["blocks"], sum(reversed(rows), []))
    stats = preview["generation"]
    expect("section count", stats["pages"], 2)
    expect("truncated report", stats["truncated"], False)
    expected = [([-1, 1, -4], 14, 9, 0), ([-1, 1, -4], 2, 0, 23), ([5, 1, -4], 25, 0, 0)]
    expect("claims", [(p["anchor"], p["placed"], p["cleared"], p["blocked"])
                      for p in stats["plans"]], expected)
    source, = stats["plans"][0]["sources"]
    expect("gate", (source["file"], source["turns"], source["cells"]), (STAMP, 1, 23))


def check_pages(grid, edits):
    width = grid["page_size"]
    expect("section width", width, 32)
    expect("shape overrides", grid["shapes"], [])
    seen = set()
    for page in grid["pages"]:
        chunk = tuple(page["chunk"])
        if chunk in seen:
            raise ValueError(f"Duplicate section {chunk}: check the checkpoint")
        seen.add(chunk)
        offset = 0
        for count, value in page["runs"]:
            if count <= 0 or offset + count > width ** 3:
                raise ValueError(f"Invalid run in {chunk}: check the checkpoint")
            # A skipped base cell differs from an explicit air edit.
            if value != 65535:
                for i in range(offset, offset + count):
                    coords = (i % width, i // width % width, i // width ** 2)
                    at = tuple(c * width + x for c, x in zip(chunk, coords))
                    expect(f"override at {at}", value, edits.pop(at, "no override"))
            offset += count
        expect(f"section length at {chunk}", offset, width ** 3)
    expect("missing overrides", edits, {})


def check(world, stage, preview):
    check_preview(preview)
    expect("version", world["version"], 11)
    expect("slot", world["settings"]["save_slot"], "gates")
    expect("graph", world["worldgen"], preview["generator"])
    expect("generator", world["grid"]["generator"], ["graph", preview["seed"]])
    expect("pin keys", list(world["stamps"]), [STAMP])
    expect("recipe", json.loads(world["stamps"][STAMP]),
           json.loads(Path(__file__).with_name("gate.blockstamp").read_text()))
    edits = {}
    if stage != "initial":
        for y, row in enumerate(GATE):
            for x, material in enumerate(row):
                if material != WALL[y][x]:
                    edits[(x + 3, y + 1, -4)] = material
    if stage == "cut":
        edits[(-3, 4, -4)] = 0
    count = len(edits)
    check_pages(world["grid"], edits)
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("stage", choices=["initial", "placed", "cut"])
    parser.add_argument("preview", type=Path, help="Saved 13 by 7 preview_worldgen slice at Z -4")
    args = parser.parse_args()
    data = args.checkpoint.read_bytes()
    preview = json.loads(args.preview.read_bytes())
    count = check(json.loads(data), args.stage, preview.get("result", preview))
    print(args.stage, "91 preview cells,", count, "overrides match", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()

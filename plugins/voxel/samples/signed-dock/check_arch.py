#!/usr/bin/env python3
"""Check every arch cell and both stair directions in a Signed dock checkpoint."""

import argparse
import hashlib
import json
from pathlib import Path


def material(grid, at):
    width = grid["page_size"]
    section = [c // width for c in at]
    x, y, z = [c % width for c in at]
    offset = (z * width + y) * width + x
    for page in grid["pages"]:
        if page["chunk"] == section:
            for count, value in page["runs"]:
                if offset < count:
                    return 0 if value == 65535 else value
                offset -= count
            raise ValueError(f"Incomplete section {section}: check the save file")
    return 0


def check(world, stage):
    grid = world["grid"]
    if grid["generator"][0] != "empty" or world["settings"]["save_slot"] != "arch":
        raise ValueError("Unexpected world: open the save for a fresh --stamps project")
    shapes = {tuple(cell): name for cell, name in grid["shapes"]}

    def expect(at, block, shape=None):
        actual = material(grid, at), shapes.get(at)
        if actual != (block, shape):
            raise ValueError(f"Cell {at} contains {actual}: expected {(block, shape)} for {stage}")

    source = [
        [1, 0, 0, 0, 1],
        [5, 0, 0, 0, 5],
        [5, 0, 0, 0, 5],
        [42, 5, 5, 5, 40],
        [0, 44, 7, 46, 0],
    ]
    target = [
        [1, 0, 0, 0, 1],
        [5, 0, 0, 0, 5],
        [5, 0, 0, 0, 5],
        [41, 5, 5, 5, 43],
        [7, 47, 7, 45, 7],
    ]
    for y in range(1, 6):
        for z in range(1, 6):
            x = z - 4
            stair = y == 4 and z == 3
            expect((-10, y, z), source[y-1][z-1], "stair east" if stair else None)
            if stage == "placed":
                expect((x, y, 0), target[y-1][z-1], "stair north" if stair else None)
            else:
                stone = y <= 2 and 2 <= z <= 4
                extra = stage == "obstructed" and y == 3 and z == 3
                lamp = y == 5 and z in (1, 5)
                expect((x, y, 0), 7 if lamp else int(stone or extra))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("stage", choices=["initial", "obstructed", "placed"])
    args = parser.parse_args()
    data = args.checkpoint.read_bytes()
    check(json.loads(data), args.stage)
    print(args.stage, "50 cells match", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()

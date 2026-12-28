#!/usr/bin/env python3
"""Check every saved override and carved subcell after a shape game tool sequence."""

import argparse
import hashlib
from itertools import product
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from saved_cells import check_grid, expect

HERE = Path(__file__).resolve().parent
BLOCKS = {
    "stone": 1, "grass": 3, "wood": 5, "leaves": 6,
    "joist": 40, "board": 41, "beam": 42,
    "awning[facing=west]": 44, "awning[facing=east]": 46,
    "bit": 52, "bar": 53, "basalt": 54,
}


def initial(game):
    edits = json.loads((HERE / game / "world.json").read_text())["edits"]
    cells = {}
    for line in edits:
        verb, *coords, name = line.split()
        if verb == "set":
            cells[tuple(map(int, coords))] = BLOCKS[name]
        else:
            expect("operation", verb, "fill")
            x, y, z, a, b, c = map(int, coords)
            for cell in product(range(x, a + 1), range(y, b + 1), range(z, c + 1)):
                cells[cell] = BLOCKS[name]
    return cells


def check(data, stage):
    world = json.loads(data)
    game = "quarry" if stage in ("clear", "mined") else "builder"
    expect("save slot", world["settings"]["save_slot"], game)
    expect("generator", world["grid"]["generator"], ["graph" if game == "quarry" else "empty", 221])
    cells = initial(game)
    cuts = []
    if game == "builder":
        cells[-3, 1, 1] = 0
        cells[-1, 1, -1] = BLOCKS["board"]
        if stage in ("roof", "chip"):
            cells[2, 1, 1] = 0
            cells[0, 4, -3] = BLOCKS["awning[facing=west]"]
        if stage == "chip":
            host = [0xFFFF] * 8
            host[3] ^= 1 << 11
            cuts.append({"cell": [-1, 1, -1], "host": host, "parts": []})
    else:
        cells[2, 1, 1] = 0
        if stage == "mined":
            cells[-1, 2, -2] = 0
            cells[-3, 1, 1] = 0
            cells[1, 1, 1] = cells[2, 1, 1] = BLOCKS["bar"]
    expect("carved cells", world["grid"].get("carved", []), cuts)
    count = len(cells)
    check_grid(world["grid"], cells)
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=["floor", "roof", "chip", "clear", "mined"])
    parser.add_argument("save", type=Path)
    parser.add_argument("--compare", type=Path)
    args = parser.parse_args()
    data = args.save.read_bytes()
    count = check(data, args.stage)
    if args.compare and data != args.compare.read_bytes():
        parser.error("Checkpoints differ: compare the same step in two fresh copies of the project")
    print(args.stage, count, "saved cells", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()

"""Bake stone inlays for ordinary VOXEL textures. No material code runs in the player."""

import json
import math
from functools import lru_cache
from pathlib import Path

from chart import write_png


ROOT = Path(__file__).parent
SQRT3 = math.sqrt(3)
HALF = 1774 / 4096  # The post's half-width in the fixed-point solid recipe.
BASALT = (47, 64, 85)
FACET = (68, 91, 114)
INK = (19, 29, 47)
GOLD = (244, 169, 43)
LIGHT = (255, 226, 120)
MORTAR = (114, 151, 164)
BAND = 9 * SQRT3 / 16


def triangle(x, y, pitch):
    """Return the triangle center. A point on the diagonal belongs to the upper half."""
    b = 2 * y * pitch / SQRT3
    a = x * pitch - b / 2
    i, j = math.floor(a), math.floor(b)
    k = 1/3 if (a - i) + (b - j) < 1 else 2/3
    return (i + k + (j + k) / 2) / pitch, (j + k) * SQRT3 / (2 * pitch)


def square(x, y, n):
    return (math.floor(x * n) + 0.5) / n, (math.floor(y * n) + 0.5) / n


def tracks(x, y):
    return min(abs(x), abs(x + SQRT3*y) / 2, abs(x - SQRT3*y) / 2)


@lru_cache(maxsize=8192)
def cap_ink(x, y, turn):
    radius = max(abs(y), abs(y)/2 + abs(x)*SQRT3/2)
    groove = tracks(x, y)
    if radius > 0.375:
        return GOLD if groove < 0.08 else INK
    if turn:
        x, y = (x + SQRT3*y)/2, (y - SQRT3*x)/2
    if radius < 0.085:
        return LIGHT
    if 0.13 < radius < 0.22:
        return MORTAR if groove > 0.06 else INK
    if -0.12 < x < -0.015 and y > 0.25:
        return INK
    if groove < 0.045:
        return LIGHT if y > 0.17 else GOLD
    if groove < 0.09:
        return INK
    return FACET if x + y > 0 else BASALT


@lru_cache(maxsize=8192)
def wall_ink(x, y):
    ridge = ((x + 0.5) * 2) % 1 - 0.5
    edge = abs(abs(y) - 0.22 + abs(ridge)*SQRT3/4)
    if edge < 0.035:
        return GOLD
    if edge < 0.078:
        return INK
    if abs(ridge) + abs(y) * SQRT3 < 0.12:
        return LIGHT
    return FACET if abs(y) < 0.19 else BASALT


@lru_cache(maxsize=1)
def square_cap():
    coords = [(i + 0.5) / 18 for i in range(-9, 9)]
    return [(x, y) for x in coords for y in coords
            if abs(y) < SQRT3/4 and abs(x) + abs(y)/SQRT3 < 0.5]


@lru_cache(maxsize=512)
def nearest_slot(x, y):
    # Assign clipped squares to the nearest painted center inside the cap.
    return min(square_cap(), key=lambda p: (p[0] - x)**2 + (p[1] - y)**2)


def sample(kind, face, u, v):
    if face == "wall":
        x, y = u - 0.5, v - 0.5
        if abs(y) >= BAND/2:
            return INK
        if kind == "triangle":
            x, y = triangle(x, y, 16)
            x = (x + 0.5) % 1 - 0.5
        else:
            x, y = square(x, y / BAND, 24)
            y *= BAND
        return wall_ink(x, y)
    center = {"left": 1-HALF, "right": HALF, "post": 0.5}[face]
    x, y = u - 0.5, (v - center) * (SQRT3/4) / HALF
    if kind == "triangle":
        x, y = triangle(x, y, 12)
    else:
        x, y = nearest_slot(*square(x, y, 18))
    return cap_ink(x, y, face == "right")


def bake(path, kind, face, size):
    def pixel(x, y):
        return sample(kind, face, (x + 0.5)/size, (y + 0.5)/size)
    write_png(path, size, size, pixel)


def edge_errors(left, right):
    """Compare one-sided colors on the common quarter-to-three-quarter cap edge."""
    crossings = {0.25, 0.75}
    for count in (12, 18):
        crossings.update(i / count for i in range(count) if 0.25 < i / count < 0.75)
    knots = sorted(crossings)
    differences = []
    for start, end in zip(knots, knots[1:]):
        u = (start + end) / 2
        if left(u, 1 - 1e-8) != right(u, 1e-8):
            differences.append((start, end))
    return differences


def build(folder, settings, arrays, kind, size):
    def baked(side):
        return lambda u, v: sample(kind, side, (int(u*size) + 0.5)/size, (int(v*size) + 0.5)/size)
    if edge_errors(baked("left"), baked("right")):
        raise ValueError("Cap colors disagree at the common edge: use a bake size divisible by 72")
    tiles = {}
    for face in ("post", "left", "right", "wall"):
        tiles[face] = f"assets/textures/inlay/{face}.png"
        bake(folder / tiles[face], kind, face, size)

    index = folder / settings["block_set"]
    block_set = json.loads(index.read_text())
    for i, (name, shift) in enumerate([("post", 0), ("left", 0.5-HALF), ("right", HALF-0.5)]):
        block = json.loads((ROOT / "basalt.blockdef").read_text())
        block.update(id=50 + 4*i, name=f"basalt_{name}", color="#ffffff",
                     textures={"top": tiles[name], "side": tiles["wall"], "bottom": tiles["wall"]})
        block["model"]["id"] = "quarry:" + name
        for point in block["model"]["extrusion"]["polygon"]:
            point[0] += shift
        asset = f"assets/blocks/basalt_{name}.blockdef"
        (folder / asset).write_text(json.dumps(block, indent=2) + "\n")
        block_set["blocks"].append(asset)
    index.write_text(json.dumps(block_set, indent=2) + "\n")

    for i, name in enumerate(("inlay", "chip", "panel")):
        stone = {"id": 62 + i, "name": name, "color": "#ffffff", "texture_projection": "surface",
                 "textures": {"all": tiles["post" if name == "panel" else "wall"]}}
        if name == "chip":
            stone["embed"] = {"into": ["inlay"]}
        settings["blocks"].append(json.dumps(stone))
    settings.update(texture_arrays=arrays, save_slot="inlay", edits=[
        "fill -12 0 -2 11 0 24 wood",
        "fill -1 0 -112 0 0 112 stone",
        "fill -5 1 2 3 3 2 inlay",
        "fill -5 4 2 3 4 2 panel",
        "shape -3 2 2 stair north", "shape 1 2 2 ramp south",
        "set -2 1 4 basalt_post", "set -1 1 4 basalt_left", "set 0 1 4 basalt_right",
    ])
    cut = [[2, 2, 6], [6, 6, 8]]
    return [
        {"op": "chip", "cell": [-1, 2, 2], "region": cut},
        {"op": "chip", "cell": [0, 2, 2], "region": cut},
        {"op": "embed", "cell": [0, 2, 2], "material": "chip", "region": cut},
    ]

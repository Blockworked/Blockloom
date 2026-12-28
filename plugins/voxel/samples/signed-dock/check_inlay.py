#!/usr/bin/env python3
"""Compare equal-slot tile art and measure ordinary nearest-filtered PNGs against their source."""

import argparse
import hashlib
import json
import math
import struct
import tempfile
import zlib
from pathlib import Path

from inlay import BAND, GOLD, HALF, LIGHT, SQRT3, bake, edge_errors, sample, square_cap
from check_arch import material


def validate(kind):
    def edge(side):
        return lambda u, v: sample(kind, side, u, v)
    assert not edge_errors(edge("left"), edge("right"))
    assert edge_errors(edge("left"), lambda u, v: edge("right")(u+1/12, v))
    if kind == "triangle":
        # Six sectors of side six. Count centers independently on both charts.
        centers = [((i + j/2 + k/2)/12, (j + k/3)*SQRT3/24)
                   for i in range(-12, 12) for j in range(-6, 6) for k in (1, 2)]
        cap = sum(abs(x) + abs(y)/SQRT3 < 0.5 for x, y in centers)
        wall = 2 * 16 * 18
    else:
        cap = len(square_cap())
        wall = 24**2
    assert (cap, wall) == (216, 576)
    return cap, wall


def oracle(kind, face):
    # A prime extent keeps probes off the regular texel grid.
    for row in range(257):
        v = (row + 0.29) / 257
        for col in range(257):
            u = (col + 0.61) / 257
            if face == "post":
                if abs(v-0.5) >= HALF or abs(u-0.5) + abs(v-0.5)/(4*HALF) >= 0.5:
                    continue
            elif abs(v-0.5) >= BAND/2:
                continue
            yield u, v, sample(kind, face, u, v)


def pixels(path, size):
    """Read the unfiltered RGB8 rows written by chart.write_png."""
    png = path.read_bytes()
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert struct.unpack(">IIBBBBB", png[16:29]) == (size, size, 8, 2, 0, 0, 0)
    assert png[37:41] == b"IDAT"
    rows = zlib.decompress(png[41:41 + int.from_bytes(png[33:37], "big")])
    stride = size * 3 + 1
    assert len(rows) == stride * size and not any(rows[::stride])

    def pixel(u, v):
        index = stride * int(v * size) + 1 + 3 * int(u * size)
        return tuple(rows[index:index+3])
    return pixel


def check_edge(kind, size, directory):
    faces = []
    for name in ("left", "right"):
        path = directory / f"{name}.png"
        bake(path, kind, name, size)
        faces.append(pixels(path, size))
    left, right = faces
    for column in range(size):
        u = (column + 0.5) / size
        if 0.25 < u < 0.75:
            assert left(u, 1-1e-8) == right(u, 0), (kind, size, column)


def measure(kind, face, size, probes, directory):
    # The player magnifies by nearest sampling. Measure the source before lighting and display.
    path = directory / f"{kind}-{face}-{size}.png"
    bake(path, kind, face, size)
    pixel = pixels(path, size)
    wrong = sum(pixel(u, v) != expected for u, v, expected in probes)
    if face == "post":
        check_edge(kind, size, directory)
    levels = sum((size >> level)**2 for level in range(size.bit_length()))
    return wrong / len(probes), path.stat().st_size, size**2 * 4, levels * 4


def check_save(path, cut):
    """Include the state bindings and every geometry bit in a comparable digest."""
    world = json.loads(path.read_bytes())
    grid = world["grid"]
    solids = world["solids"]
    assert world["settings"]["save_slot"] == "inlay"
    for i, (name, start) in enumerate((("post", 274), ("left", 548), ("right", 0))):
        block = 50 + 4*i
        assert material(grid, [i - 2, 1, 4]) == block
        key = "quarry:" + name
        for j, facing in enumerate(("south", "west", "north", "east")):
            binding = solids["bindings"][str(block+j)]
            assert (binding["solid"], binding["facing"]) == (key, facing)
        spec = solids["recipes"][key]["primitive"]["extrusion"]
        expected = [[start+x, z] for x, z in (
            (0, 1024), (1774, 0), (3548, 1024), (3548, 3072), (1774, 4096), (0, 3072))]
        assert spec["polygon"] == expected and spec["y"] == [0, 4096]
    for x in range(-5, 4):
        for y in range(1, 5):
            assert material(grid, [x, y, 2]) == (64 if y == 4 else 62)
    assert ((1, 2, 2), "ramp south") in [(tuple(c), s) for c, s in grid["shapes"]]
    carved = {tuple(c["cell"]): c for c in grid.get("carved", [])}
    assert len(carved) == (2 if cut else 0)
    if cut:
        patch = [0] * 6 + [sum(1 << (8*y+x) for x in range(2, 6) for y in range(2, 6))] * 2
        for x in (-1, 0):
            data = carved[x, 2, 2]
            assert data["host"] == [(2**64 - 1) ^ bits for bits in patch]
            if x == -1:
                assert not data["parts"]
            else:
                part, = data["parts"]
                assert part[1:] == [63, patch]
    cells = json.dumps([grid, solids], sort_keys=True, separators=(",", ":")).encode()
    print("Cut" if cut else "Intact", "grid and shapes", hashlib.sha256(cells).hexdigest())


def check_assets(project, game):
    """Compare the four authored tiles and all bindings with a loose native export."""
    assert (game / "game.pack").is_file()
    digest = hashlib.sha256()
    files = [f"assets/textures/inlay/{face}.png" for face in ("post", "left", "right", "wall")]
    files += [f"assets/blocks/basalt_{name}.blockdef" for name in ("post", "left", "right")]
    for name in files:
        data = (project / name).read_bytes()
        assert data and (game / name).read_bytes() == data, name
        digest.update(hashlib.sha256(data).digest())
    print("Four textures and three blocks", digest.hexdigest())


def check_zoom(path, kind, size):
    """Project the Z view's pixel centers onto the cap plane without using the game mesh."""
    from PIL import Image
    with Image.open(path) as source:
        assert source.size == (960, 720), "Unexpected view: capture the game area at 960 by 720"
        frame = source.convert("RGB")
    f = 360 / math.tan(math.radians(75 / 2))
    s, c = math.sin(math.radians(80)), math.cos(math.radians(80))
    cases = art_errors = bake_errors = seam = seam_errors = 0
    faces = [("post", -1.5), ("left", -HALF), ("right", HALF)]
    for row in range(frame.height):
        dy = (row + 0.5 - 360) / f
        distance = (2.82 + 0.7 - 2) / (s + c*dy)
        z = 4.77 - distance * (c - s*dy)
        if not 4 < z < 5:
            continue
        for col in range(frame.width):
            x = -0.5 + distance * (col + 0.5 - 480) / f
            if not -2 < x < 1:
                continue
            face, center = faces[math.floor(x) + 2]
            # Exclude 0.005 cell at silhouettes and mixed-coverage edges.
            if abs(x-center) > HALF-0.005 or abs(z-4.5)+abs(x-center)/(4*HALF) > 0.495:
                continue
            u, v = z % 1, x % 1
            art = sample(kind, face, u, v)
            texel = sample(kind, face, (int(u*size)+0.5)/size, (int(v*size)+0.5)/size)
            red, _, blue = frame.getpixel((col, row))
            gold = red > blue
            cases += 1
            art_errors += (art in (GOLD, LIGHT)) != gold
            mismatch = (texel in (GOLD, LIGHT)) != gold
            bake_errors += mismatch
            if abs(x) < 0.025:
                seam += 1
                seam_errors += mismatch
    print(f"{cases} cap samples, art mismatch {art_errors/cases:.6f}, "
          f"bake mismatch {bake_errors/cases:.6f}, edge errors {seam_errors}/{seam}")
    assert seam and seam_errors == 0 and art_errors / cases < 0.02


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sizes", type=int, nargs="+", default=[24, 48, 72, 96, 144, 192, 288, 384])
    parser.add_argument("--save", type=Path, help="Check a saved inlay scene instead of comparing bakes")
    parser.add_argument("--cut", action="store_true", help="Expect both cuts and the embedded piece")
    parser.add_argument("--assets", nargs=2, metavar=("PROJECT", "GAME"), type=Path,
                        help="Compare project art and block assets to an exported game folder")
    parser.add_argument("--zoom", type=Path, help="Check the first-person Z view (requires Pillow)")
    parser.add_argument("--art", choices=["triangle", "square"])
    parser.add_argument("--bake-size", type=int, default=288)
    args = parser.parse_args()
    if args.zoom:
        if not args.art or not 16 <= args.bake_size <= 512:
            parser.error("Missing artwork or invalid width: specify --art and a size from 16 to 512")
        check_zoom(args.zoom, args.art, args.bake_size)
    if args.assets:
        check_assets(*args.assets)
    if args.save:
        check_save(args.save, args.cut)
        return
    if args.cut:
        parser.error("Missing checkpoint: use --save with --cut")
    if args.assets or args.zoom:
        return
    if not all(16 <= n <= 512 for n in args.sizes):
        parser.error("Invalid test texture: choose 16 to 512 pixels")
    print("art,face,slots,width,mismatch,png,rgba8,rgba8_with_mips")
    with tempfile.TemporaryDirectory() as tmp:
        for kind in ("square", "triangle"):
            for face, count in zip(("post", "wall"), validate(kind)):
                probes = list(oracle(kind, face))
                for size in args.sizes:
                    err, packed, decoded, levels = measure(kind, face, size, probes, Path(tmp))
                    print(f"{kind},{face},{count},{size},{err:.6f},{packed},{decoded},{levels}")


if __name__ == "__main__":
    main()

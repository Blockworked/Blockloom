"""Generate small test patterns with an exact color at each texel."""

import json
import struct
import zlib


def write_png(path, width, height, color):
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data +
                struct.pack(">I", zlib.crc32(kind + data)))

    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows.extend(color(x, y))
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" +
                     chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
                     chunk(b"IDAT", zlib.compress(rows, level=9)) + chunk(b"IEND", b""))


def marker(color):
    def sample(x, y):
        if (x in (3, 4) and 3 <= y < 12) or (y in (10, 11) and 3 <= x < 9):
            return (255, 244, 208)
        if x in (10, 11) and y in (3, 4):
            return (31, 35, 40)
        return color
    return sample


def wall(folder, settings, arrays, variation=False):
    red, blue = (244, 40, 22), (20, 59, 245)
    ink, chalk = (22, 22, 22), (250, 250, 250)
    patterns = [
        ("checker", 16, lambda x, y: (red, blue)[(x + y) % 2]),
        ("inset", 16, lambda x, y: (red, blue)[(x + y) % 2]),
        ("fine", 64, lambda x, y: (ink, chalk)[(x + y) % 2]),
        ("bands", 16, lambda x, y: (red, blue)[(x // 8) ^ (y // 8)]),
    ]
    alternate = []
    if variation:
        for i, fill in enumerate([(172, 88, 39), (42, 125, 119), (125, 64, 96)]):
            path = f"assets/textures/chart/stone{i}.png"
            write_png(folder / path, 16, 16, marker(fill))
            alternate.append(path)
    for i, (name, size, color) in enumerate(patterns):
        path = f"assets/textures/chart/{name}.png"
        definition = {"name": name, "id": 50 + i, "color": "#ffffff", "textures": {"all": path}}
        if variation and name in ("checker", "inset"):
            color = marker((46, 76, 130))
            definition["texture_variation"] = {"faces": ["top", "side", "bottom"],
                                               "turns": True, "tiles": alternate}
        write_png(folder / path, size, size, color)
        if name == "inset":
            definition["embed"] = {"into": ["checker"]}
        settings["blocks"].append(json.dumps(definition))

    settings.update(texture_arrays=arrays, persistent=False, edits=[
        "fill -12 0 -2 11 0 24 wood",
        "fill -1 0 -112 0 0 112 stone",
        "fill -5 1 2 3 1 2 bands",
        "fill -5 2 2 3 3 2 checker",
        "fill -5 4 2 3 5 2 fine",
        "shape -3 2 2 stair north", "shape 1 2 2 ramp south",
    ])
    cut = [[2, 2, 6], [6, 6, 8]]
    return [
        {"op": "chip", "cell": [-1, 2, 2], "region": cut},
        {"op": "chip", "cell": [0, 2, 2], "region": cut},
        {"op": "embed", "cell": [0, 2, 2], "material": "inset", "region": cut},
    ]

"""Draws the sample's own reference pictures: a height picture, a colored
map of the same valley and a skyline. They stand in for what a creator would
bring, so they owe nothing to the noise that worldgen uses."""

import math
import struct
import zlib

SIZE = 192
LAKE = 27
GRASS, SAND, WATER, UNKNOWN = (90, 160, 80), (216, 200, 120), (63, 118, 196), (150, 60, 150)


def png(path, width, height, pixel):
    rows = b"".join(
        b"\0" + b"".join(bytes(pixel(x, y)) for x in range(width)) for y in range(height)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 9))
        + chunk(b"IEND", b"")
    )


def ground(x, z):
    """Round downs with ponds between them, in blocks above zero."""
    a = math.sin(x / 17.0 + 1.3 * math.sin(z / 29.0)) * math.cos(z / 21.0 + 0.8 * math.sin(x / 37.0))
    b = math.sin((x + z) / 11.0) * math.cos((x - 1.7 * z) / 13.0)
    c = math.sin(x / 61.0 + 2.0) + math.cos(z / 53.0 + 0.6)
    return round(33 + 7.5 * a + 2.2 * b + 2.6 * c)


def cover(x, z):
    # The corner nobody mapped.
    if x > 150 and z > 150:
        return UNKNOWN
    top = ground(x, z)
    return WATER if top <= LAKE else SAND if top <= LAKE + 1 else GRASS


def draw(folder):
    folder.mkdir(parents=True, exist_ok=True)
    png(folder / "valley-heights.png", SIZE, SIZE, lambda x, z: (max(ground(x, z), LAKE) * 4,) * 3)
    png(folder / "valley-map.png", SIZE, SIZE, cover)

    def far(x):
        t = x / 320 * math.tau
        return 96 - 34 * abs(math.sin(t * 1.4 + 0.5)) - 9 * abs(math.sin(t * 3.7)) - 3 * math.sin(t * 9)

    png(folder / "skyline.png", 320, 180, lambda x, y: (143, 184, 224) if y < far(x) else (120, 122, 128))

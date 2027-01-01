#!/usr/bin/env python3
"""Makes Fir.glb and Lighthouse.glb: flat shaded, each in a box one metre
wide, so a model's scale is its size in metres."""
import json
import math
import pathlib
import struct

HERE = pathlib.Path(__file__).parent


def ring(radius, y, sides, turn=0.0):
    step = 2 * math.pi / sides
    return [
        (radius * math.sin(turn + k * step), y, radius * math.cos(turn + k * step))
        for k in range(sides)
    ]


def barrel(profile, sides, turn=0.0):
    """Triangles of a turned shape. `profile` is radius and height, upward."""
    rings = [ring(r, y, sides, turn) for r, y in profile]
    out = []
    for low, high in zip(rings, rings[1:]):
        for k in range(sides):
            a, b = low[k], low[(k + 1) % sides]
            c, d = high[(k + 1) % sides], high[k]
            out += [(a, b, c), (a, c, d)]
    return [t for t in out if area(t) > 1e-12]


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def normal(t):
    a, b, c = t
    n = cross([b[i] - a[i] for i in range(3)], [c[i] - a[i] for i in range(3)])
    return n, math.sqrt(sum(x * x for x in n))


def area(t):
    return normal(t)[1]


def write(name, parts):
    blob, views, accessors, prims, materials = b"", [], [], [], []
    for color, rough, glow, triangles in parts:
        points, normals = [], []
        for t in triangles:
            n, long = normal(t)
            points += t
            normals += [tuple(x / long for x in n)] * 3
        first = len(accessors)
        for values in (points, normals):
            views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": 12 * len(values)})
            blob += b"".join(struct.pack("<3f", *v) for v in values)
            accessors.append({
                "bufferView": len(views) - 1, "componentType": 5126, "count": len(values),
                "type": "VEC3",
                "min": [min(v[i] for v in values) for i in range(3)],
                "max": [max(v[i] for v in values) for i in range(3)],
            })
        material = {"pbrMetallicRoughness": {
            "baseColorFactor": [*color, 1.0], "metallicFactor": 0.0, "roughnessFactor": rough}}
        if glow:
            material["emissiveFactor"] = list(glow)
        materials.append(material)
        prims.append({"attributes": {"POSITION": first, "NORMAL": first + 1},
                      "material": len(materials) - 1})
    doc = {
        "asset": {"version": "2.0", "generator": "res/samples/round-worlds/make.py"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "name": name}],
        "meshes": [{"name": name, "primitives": prims}], "materials": materials,
        "buffers": [{"byteLength": len(blob)}], "bufferViews": views, "accessors": accessors,
    }
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    whole = struct.pack("<II", len(text), 0x4E4F534A) + text
    whole += struct.pack("<II", len(blob), 0x004E4942) + blob
    data = struct.pack("<III", 0x46546C67, 2, 12 + len(whole)) + whole
    (HERE / f"{name}.glb").write_bytes(data)


def fir():
    trunk = barrel([(0.055, -0.5), (0.035, -0.22), (0.0, -0.20)], 6)
    green = []
    for k, (wide, low, high) in enumerate(
        [(0.50, -0.32, 0.06), (0.41, -0.12, 0.24), (0.30, 0.08, 0.39), (0.18, 0.26, 0.50)]
    ):
        green += barrel([(0.0, low + 0.05), (wide, low), (0.0, high)], 9, k * 0.5)
    return [((0.13, 0.075, 0.045), 0.95, None, trunk), ((0.032, 0.095, 0.045), 0.9, None, green)]


def lighthouse():
    def wide(y):
        return 0.46 - 0.20 * (y + 0.5) / 0.74

    marks = [-0.5, -0.30, -0.14, 0.02, 0.14, 0.24]
    white, red = [], []
    for k, (a, b) in enumerate(zip(marks, marks[1:])):
        (red if k % 2 else white).extend(barrel([(wide(a), a), (wide(b), b)], 16))
    deck = barrel([(0.0, 0.235), (0.40, 0.235), (0.40, 0.265), (0.0, 0.265)], 16)
    lamp = barrel([(0.17, 0.265), (0.17, 0.39)], 10)
    cap = barrel([(0.0, 0.385), (0.26, 0.385), (0.05, 0.47), (0.02, 0.5), (0.0, 0.5)], 16)
    return [
        ((0.84, 0.82, 0.76), 0.7, None, white),
        ((0.50, 0.045, 0.035), 0.6, None, red),
        ((0.06, 0.065, 0.075), 0.5, None, deck),
        ((1.0, 0.85, 0.5), 0.2, (1.0, 0.78, 0.42), lamp),
        ((0.33, 0.03, 0.025), 0.5, None, cap),
    ]


write("Fir", fir())
write("Lighthouse", lighthouse())

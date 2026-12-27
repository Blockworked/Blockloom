"""One bevelled paving stone. The script supplies its pose and marker."""

import json
import math
import struct


def stone(path, yaw, radius):
    attributes = {"POSITION": [], "NORMAL": [], "COLOR_0": []}

    def triangle(a, b, c, color):
        u, v = [[x - y for x, y in zip(p, a)] for p in (b, c)]
        n = [u[i - 2] * v[i - 1] - u[i - 1] * v[i - 2] for i in range(3)]
        for p in (a, b, c):
            attributes["POSITION"].append(p)
            attributes["NORMAL"].append([x / math.hypot(*n) for x in n])
            attributes["COLOR_0"].append(color)

    def edge(i, size, height):
        a = yaw + math.pi * (i / 3 + 1 / 6)
        return [radius * size * math.cos(a), height, radius * size * math.sin(a)]

    for i in range(6):
        top, lip, side = (0.43, 0.63, 0.57), (0.67, 0.80, 0.72), (0.075, 0.17, 0.21)
        triangle([0., 0., 0.], edge(i + 1, 0.89, 0), edge(i, 0.89, 0), top)
        for a, y, b, z, tint in [(0.89, 0, 0.96, -0.05, lip), (0.96, -0.05, 0.96, -0.32, side)]:
            p, q = edge(i, a, y), edge(i + 1, a, y)
            s, t = edge(i, b, z), edge(i + 1, b, z)
            triangle(p, q, t, tint)
            triangle(p, t, s, tint)
    doc = {"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
           "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0., "roughnessFactor": 0.85}}],
           "meshes": [{"primitives": [{"attributes": {k: i for i, k in enumerate(attributes)}, "material": 0}]}],
           "bufferViews": [], "accessors": []}
    data = bytearray()
    for i, values in enumerate(attributes.values()):
        doc["bufferViews"].append({"buffer": 0, "byteOffset": len(data), "byteLength": 12 * len(values),
                                   "target": 34962})
        doc["accessors"].append({"bufferView": i, "componentType": 5126, "type": "VEC3", "count": len(values),
                                 "min": list(map(min, zip(*values))), "max": list(map(max, zip(*values)))})
        data.extend(b"".join(struct.pack("<3f", *v) for v in values))
    doc["buffers"] = [{"byteLength": len(data)}]
    header = json.dumps(doc, separators=(",", ":")).encode()
    header += b" " * (-len(header) % 4)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(struct.pack("<4sIII4s", b"glTF", 2, 28 + len(header) + len(data), len(header), b"JSON")
                     + header + struct.pack("<I4s", len(data), b"BIN\0") + data)

"""Create three stock model selection controls from an existing 3D pack."""
from pathlib import Path
import json
import struct
import sys


def glb(selected):
    # First scene draws red. The other draws green. Both use asymmetric branches.
    vertices = struct.pack("<9f", -.45, -.4, 0, .45, -.4, 0, .2, .4, 0)
    doc = {
        "asset": {"version": "2.0"},
        "scene": 0 if selected is None else selected,
        "scenes": [{"nodes": [0, 1]}, {"nodes": [4]}],
        "nodes": [
            {"name": "Right", "children": [2], "translation": [.6, 0, 0]},
            {"name": "Left", "children": [3], "translation": [-.6, .25, 0]},
            {"name": "Jaw", "mesh": 0},
            {"name": "jaw", "mesh": 0, "scale": [.5, .5, .5]},
            {"name": "Other", "mesh": 1},
        ],
        "buffers": [{"byteLength": len(vertices)}],
        "bufferViews": [{"buffer": 0, "byteLength": len(vertices), "target": 34962}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                       "min": [-.45, -.4, 0], "max": [.45, .4, 0]}],
        "extensionsUsed": ["KHR_materials_unlit"],
        "materials": [{"extensions": {"KHR_materials_unlit": {}}, "doubleSided": True,
                       "pbrMetallicRoughness": {"baseColorFactor": color}}
                      for color in ([1, 0, 0, 1], [0, 1, 0, 1])],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": i}]}
                   for i in range(2)],
    }
    if selected is None:
        doc["scenes"] = [{"nodes": [0]}]
        doc["nodes"] = [{"name": "Jaw", "mesh": 1}]
    data = json.dumps(doc).encode()
    data += b" " * (-len(data) % 4)
    return (struct.pack("<4sIII4s", b"glTF", 2, 28 + len(data) + len(vertices), len(data), b"JSON")
            + data + struct.pack("<I4s", len(vertices), b"BIN\0") + vertices)


def generate(source, out):
    out.mkdir()
    pack = json.loads(source.read_text())
    scene, = pack["project"]["scenes"]
    actor = next(a for a in scene["actors"] if a["name"] == "breast")
    scene["actors"] = [actor]
    for k in ("lists", "variables", "strands"):
        actor[k] = []
    actor["components"] = [
        {"component": "Place", "placement": {"position": [-1.125, 0, 0]}},
        {"component": "Render", "visible": True, "layer": 0},
    ]
    for label, selected in (("single", None), ("first", 0), ("second", 1)):
        path = label + ".glb"
        (out / path).write_bytes(glb(selected))
        actor["components"].append({"component": "Look", "visual": {
            "shape": "Model", "path": path, "tint": "#FFFFFF", "scale": [1, 1, 1]}})
        (out / (label + ".pack")).write_text(json.dumps(pack))
        actor["components"].pop()


if __name__ == "__main__":
    generate(*map(Path, sys.argv[1:]))

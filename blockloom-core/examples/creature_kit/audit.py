"""Independent clearance oracle for the final open-route example packs."""
import json
from pathlib import Path
from copy import deepcopy
import sys

import numpy as np


def require(ok, message):
    if not ok:
        raise ValueError(message)


def decode(actor, dimensions):
    name = actor["name"]
    parts = {c["component"]: c for c in actor["components"]}
    place = parts["Place"]["placement"]
    require(place["scale"] == 1 and place.get("stretch", [1] * 3) == [1] * 3
            and not any(place["rotation"]), f"{name}: unsupported transform")
    collider = parts["Collider"]["collider"]
    require(parts["Render"]["visible"] and collider["enabled"] and not collider["trigger"]
            and collider["geometry"]["kind"] == "FromLook"
            and not any(collider["center"]) and not any(collider["rotation"]),
            f"{name}: restore matching visible solid")
    look = parts["Look"]["visual"]
    half = (np.array(look["size"]) / 2 if "size" in look
            else np.full(dimensions, look["radius"]))
    require(len(half) == dimensions and np.all(half > 0), f"{name}: invalid extent")
    tracks = {v["name"]: [i["value"] for i in v["items"]] for v in actor["lists"]}
    length = len(next(iter(tracks.values()))) if tracks else 1
    start = place["position"][:dimensions]
    path = np.array([tracks.get(axis, [v] * length) for axis, v in zip("XYZ", start)]).T
    require(np.isfinite(path).all() and np.allclose(path[0], start), f"{name}: bad spawn")
    if tracks:
        rb = parts["Rigidbody"]["rigidbody"]
        require(rb["simulated"] and rb["body_type"] == "Kinematic",
                f"{name}: missing kinematic body")
    return path, half


def blocked(path, half, centre, extent):
    # Intersect the three closed time intervals, independently of the kit's union box.
    p = path[:-1] - centre
    v = np.diff(path, axis=0)
    size = extent + half
    moving = v != 0
    a = (-size - p) / np.where(moving, v, 1)
    b = (size - p) / np.where(moving, v, 1)
    enter = np.where(moving, np.minimum(a, b), 0).max(axis=1)
    leave = np.where(moving, np.maximum(a, b), 1).min(axis=1)
    hit = (moving | (np.abs(p) <= size)).all(axis=1)
    return np.flatnonzero(hit & (np.maximum(enter, 0) <= np.minimum(leave, 1)))


def round_hit(a, b, radius, centre, box):
    # Squared distance to an AABB is quadratic between changes of closest feature.
    start = a - centre
    v = b - a
    cuts = {0., 1.}
    for x, speed, r in zip(start, v, box):
        if speed:
            cuts.update(t for t in ((-r-x)/speed, (r-x)/speed) if 0 < t < 1)
    boundaries = sorted(cuts)
    for left, right in zip(boundaries, boundaries[1:]):
        mid = start + v * ((left+right)/2)
        moving = np.where(abs(mid) > box, v, 0)
        delta = start - np.clip(mid, -box, box)
        t = np.clip(-moving.dot(delta) / max(1.e-20, moving.dot(moving)), left, right)
        d = np.maximum(abs(start + v*t) - box, 0)
        if d.dot(d) <= radius*radius:
            return True
    return False


def audit(pack):
    scene, = pack["project"]["scenes"]
    dim = 2 if scene["world"]["mode"] == "TwoD" else 3
    actors = {a["name"]: a for a in scene["actors"]}
    require(len(actors) == len(scene["actors"]), "Duplicate names")
    parts = {name: decode(a, dim) for name, a in actors.items()
             if name not in ("Receiver", "Crossing check")}
    fixed = {k: (p[0], h) for k, (p, h) in parts.items() if len(p) == 1}
    for name, (path, half) in parts.items():
        if name in fixed:
            continue
        for block, (c, h) in fixed.items():
            floor = block in ("Mud", "Lagoon") and name.endswith(" Toe")
            # Skip broad-phase misses before intersecting each interval.
            pad = -1e-5 if floor else 0
            if np.any((path.max(0) + half < c-h-pad) | (path.min(0) - half > c+h+pad)):
                continue
            hits = blocked(path, half, c, h + pad)
            if hits.size:
                look = next(part["visual"] for part in actors[name]["components"] if part["component"]=="Look")
                for t in hits:
                    if "radius" not in look or round_hit(path[t],path[t+1],half[0],c,h):
                        raise ValueError(f"{name} strikes {block} during tick {t}")
    if "key" in parts:
        handle, grip = parts["handle"]
        key, load = parts["key"]
        jaw, _ = parts["jaw"]
        require(len(key) == 301 and set(fixed) == {"Port 0", "Port 1"}, "Incomplete port")
        require(key[0, 0] - load[0] > fixed["Port 0"][0][0] > key[-1, 0] + load[0],
                "Key did not traverse the port")
        require(np.allclose(key - handle, key[0] - handle[0], atol=1e-4), "Handle slipped")
        parent, = [c["parent"] for c in actors["handle"]["components"] if c["component"] == "Parent"]
        require(parent == actors["key"]["id"], "Detached handle")
        held = slice(70, 239)
        require(np.allclose(key[held] - jaw[held], key[70] - jaw[70], atol=1e-4)
                and np.allclose(key[:71], key[0]) and np.allclose(key[238:], key[-1]),
                "Carry or release track inconsistent")
        for name, sign in (("upper.tip", 1), ("lower.tip", -1)):
            tip, extent = parts[name]
            offset = np.zeros(dim)
            offset[1] = sign * (extent[1] + grip[1])
            require(np.allclose(tip[held] - handle[held], offset, atol=1e-4),
                    f"{name}: lost contact")
        y = parts["crest"][0][:, 1] - parts["head"][0][:, 1]
        require(np.array_equal(np.flatnonzero(y > y[0] + .01), np.arange(132, 164)),
                "Crest mistimed")
    else:
        for family, floor in (("Crawler", "Mud"), ("Wader", "Lagoon")):
            hull = parts[f"{family} Hull"][0]
            require(hull[0, 0] < -2 and hull[-1, 0] > 2, f"{family}: short crossing")
            c, h = fixed[floor]
            planted = np.zeros(len(hull) - 1, dtype=bool)
            for name, (path, half) in parts.items():
                if name.startswith(family) and name.endswith(" Toe"):
                    support = np.abs(path[:, 1] - half[1] - c[1] - h[1]) < 1e-5
                    support &= (np.abs(path[:, [0, 2]] - c[[0, 2]]) + half[[0, 2]]
                                <= h[[0, 2]]).all(axis=1)
                    planted |= support[:-1] & support[1:] & (np.linalg.norm(
                        np.diff(path, axis=0), axis=1) < 1e-4)
            require(planted.all(), f"{family}: lost support")


def challenge(pack):
    """The beak still fits. Narrow the actual exported port around a carried key."""
    changed = deepcopy(pack)
    scene, = changed["project"]["scenes"]
    unit = 12.5 if scene["world"]["mode"] == "TwoD" else 0.125
    for actor in scene["actors"]:
        if actor["name"].startswith("Port "):
            place, = [c["placement"] for c in actor["components"] if c["component"] == "Place"]
            place["position"][1] = (-1 if actor["name"] == "Port 0" else 1) * unit * 7.25
    try:
        audit(changed)
    except ValueError as error:
        if not str(error).startswith("key strikes Port"):
            raise
        return
    raise ValueError("Expected the load to hit the narrowed port")


if __name__ == "__main__":
    for file in sys.argv[1:]:
        audit(json.loads(Path(file).read_text()))
        print(file, "clearance passed")

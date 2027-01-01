"""Second opinion on the saved geometry. This never supplies a gameplay result."""
import argparse
import hashlib
from io import BytesIO
import json
from pathlib import Path
import struct

import numpy as np
from PIL import Image

from audit import require
from clearance import check_floor, check_payload, intervals


def mesh(data, proof):
    magic, version, size, count, tag = struct.unpack_from("<4sIIII", data)
    require((magic, version, size, tag) == (b"glTF", 2, len(data), 0x4e4f534a), "Invalid GLB")
    gltf = json.loads(data[20:20 + count])
    buf = memoryview(data)[28 + count:]

    def view(index):
        item = gltf["bufferViews"][index]
        start = item.get("byteOffset", 0)
        return buf[start:start + item["byteLength"]]

    def values(index):
        a = gltf["accessors"][index]
        dtype = {5126: "<f4", 5125: "<u4"}[a["componentType"]]
        return np.frombuffer(view(a["bufferView"]), dtype=dtype).reshape(a["count"], -1)

    tris, vertices = [], []
    texture = 0
    if "images" in gltf:
        img = Image.open(BytesIO(view(gltf["images"][0]["bufferView"])))
        img.load()
        proof["image"] = np.asarray(img)[:, :, :3]
        texture = 4 * img.width * img.height
        require(gltf["samplers"][0]["minFilter"] == 9987, "Unfiltered atlas")
    for part in gltf["meshes"][0]["primitives"]:
        attrs = part["attributes"]
        pos = values(attrs["POSITION"]) * [-100., 100., -100.]
        normal = values(attrs["NORMAL"]) * [-1., 1., -1.]
        ix = values(part["indices"]).reshape(-1, 3)
        tri = pos[ix]
        require(np.isfinite(pos).all() and np.isfinite(normal).all(), "Non-finite vertex")
        rel = tri[:, 1:] - tri[:, :1]
        cross = np.cross(rel[:, 0], rel[:, 1])
        require((np.linalg.norm(cross, axis=1) > 1e-9).all(), "Degenerate triangle")
        require(np.allclose(np.linalg.norm(normal, axis=1), 1., atol=1e-5), "Invalid normals")
        if texture:
            uv = values(attrs["TEXCOORD_0"])
            require(np.all((uv > 0.) & (uv < 1.)), "UV reaches atlas edge")
        else:
            rgb = values(attrs["COLOR_0"])
            require(np.all((rgb >= 0.) & (rgb <= 1.)), "Invalid cell colour")
        if texture:
            proof.setdefault("paint", []).append(uv[ix])
            dx = np.ptp(tri[:, :, 0], axis=1)
            du = np.ptp(uv[ix][:, :, 0], axis=1)
            valid = dx > .1
            proof.setdefault("density", []).extend((img.width * du[valid]/dx[valid]).tolist())
        else:
            proof.setdefault("paint", []).append(rgb[ix])
        vertices.append(pos)
        tris.append(tri)
    return np.concatenate(vertices), np.concatenate(tris), texture


def rotations(angles):
    result = np.broadcast_to(np.eye(3), (len(angles), 3, 3)).copy()
    for axis in (0, 1, 2):
        i, j = (axis+1) % 3, (axis+2) % 3
        turn = np.broadcast_to(np.eye(3), result.shape).copy()
        t = np.deg2rad(angles[:, axis])
        turn[:, i, i] = turn[:, j, j] = np.cos(t)
        turn[:, i, j], turn[:, j, i] = -np.sin(t), np.sin(t)
        result = result @ turn
    return result


def rows(actor):
    return {c["component"]: c for c in actor["components"]}


def samples(actor, flat):
    place = rows(actor)["Place"]["placement"]
    require(place["scale"] == 1 and place.get("stretch", [1]*3) == [1]*3, "Unexpected scale")
    channels = {v["name"]: [i["value"] for i in v["items"]] for v in actor["lists"]}
    length = max((len(v) for v in channels.values()), default=1)
    start = place["position"] + place["rotation"]
    track = np.array([channels.get(key, [v]*length) for key, v in zip(
        ["X", "Y", "Z", "Pitch", "Yaw", "Roll"], start)]).T
    require(np.allclose(track[0], start) and np.isfinite(track).all(), "Bad first key")
    p = track[:, :3] * ([1., 1., 0.] if flat else 100.)
    return p, rotations(track[:, 3:])


def stock(actor, flat):
    look = rows(actor)["Look"]["visual"]
    shape = look["shape"]
    if shape in ("Sphere", "Circle"):
        radius = look["radius"]
        h = np.full(3, radius)
    else:
        h = np.array((look["size"] + [0.])[:3])/2
    return h * ([1., 1., 0.] if flat else 100.)


class Solid:
    def __init__(self, key, actor, folder, flat):
        self.name = key
        self.at, self.angles = samples(actor, flat)
        self.flat = flat
        parts = rows(actor)
        look = parts["Look"]["visual"]
        collider = next(c["collider"] for c in actor["components"] if c["component"]=="Collider" and not c["collider"]["trigger"])
        require(parts["Render"]["visible"] and collider["enabled"] and not collider["trigger"]
                and not any(collider["center"]), f"{key} inactive")
        self.texture = self.triangles = self.count = 0
        self.proof = {}
        self.mesh = None
        self.mask = None
        if look["shape"] in ("Image", "Model"):
            data = (folder / look["path"]).read_bytes()
            require(hashlib.sha256(data).hexdigest() == Path(look["path"]).stem, f"{key} changed")
            shape = collider["geometry"]["shape"]
            if flat:
                img = Image.open(BytesIO(data)).convert("RGBA")
                self.step = np.array(look["size"]) / img.size
                self.texture = 4 * img.width * img.height
                self.proof["image"] = np.asarray(img)[:, :, :3]
                self.mask = np.asarray(img)[:, :, 3] > 127
                require(shape["kind"] == "Polygon", f"{key} has no polygon")
                hull = np.asarray(shape["points"])
                self.points = np.column_stack((hull, np.zeros(len(hull))))
                self.centres = np.array(img.size) * 0.5
            else:
                require(shape["kind"] == "TriangleMesh" and shape["mesh"] == look["path"]
                        and collider["rotation"] == [0., 180., 0.], f"{key} mismatch")
                self.points, self.mesh, self.texture = mesh(data, self.proof)
                self.triangles = len(self.mesh)
                self.count = len(self.points)
        else:
            self.half = stock(actor, flat)
            self.points = np.array([[x, y, z] for x in [-1,1] for y in [-1,1]
                                    for z in [-1,1]]) * self.half
        self.lo, self.hi = self.bounds()

    def bounds(self):
        # Project actual vertex positions once per distinct orientation.
        unique, order = np.unique(self.angles.reshape(-1, 9), axis=0, return_inverse=True)
        sets = [self.points @ m.reshape(3, 3).T for m in unique]
        return tuple(np.array([fn(s, axis=0) for s in sets])[order]+self.at
                     for fn in [np.min, np.max])

    def crossings(self, point, axis=2):
        # Signed triangle intersections distinguish nested shells from a missing joint.
        j, k = (axis+1)%3, (axis+2)%3
        a, b, c = self.mesh.transpose(1, 0, 2)
        u, v = b-a, c-a
        d = point-a
        det = u[:, j]*v[:, k] - u[:, k]*v[:, j]
        denom = np.where(abs(det) < 1e-10, 1, det)
        s = (d[:, j]*v[:, k]-d[:, k]*v[:, j])/denom
        t = (u[:, j]*d[:, k]-u[:, k]*d[:, j])/denom
        ok = (s >= 0.) & (t >= 0.) & (s+t <= 1.) & (abs(det) >= 1e-10)
        z = a[:, axis] + s*u[:, axis] + t*v[:, axis]
        return z[ok], np.sign(det[ok])

    def inside(self, point):
        if self.mask is not None:
            x, y = np.floor(self.centres+point[:2]*[1.,-1.]/self.step).astype(int)
            return 0 <= x < self.mask.shape[1] and 0 <= y < self.mask.shape[0] and self.mask[y, x]
        q = point + [1.347e-5, 2.301e-5, 0.]
        z, sign = self.crossings(q)
        return abs(sign[z > q[2]].sum()) > 0.

    def pad(self, sign):
        if self.mask is not None:
            rows = np.flatnonzero(self.mask[:, int(self.centres[0])])
            edges = (self.centres[1]-rows-0.5)*self.step[1]
            return np.min(sign*edges)-self.step[1]/2.
        y, _ = self.crossings(np.array([.00137,0,.00239]), 1)
        return np.min(y*sign)


def sorted_rows(arr):
    r = arr.round(4)
    return r[np.lexsort(r.T)]


def check(folder):
    game = json.loads((folder/"game.pack").read_bytes())["project"]
    roles = json.loads((folder/"rig.json").read_bytes())["roles"]
    book = json.loads((folder/"surfaces.json").read_bytes())
    flat = book["profile"] == "Planar"
    actors = {a["id"]:a for a in game["scenes"][0]["actors"]}
    parts = {k:Solid(k, actors[r["actor"]], folder, flat) for k, r in roles.items()}
    summary = {q:sum(getattr(s, q) for s in parts.values())
               for q in ["count", "triangles", "texture"]}
    from audit_pattern import check_pattern
    check_pattern(parts, book, summary)
    margin = float("inf")
    for wall in book["obstacles"]:
        pos, _ = samples(actors[wall], flat)
        half = stock(actors[wall], flat)
        for key, part in parts.items():
            clear = intervals(part, pos, half)
            require(np.min(clear) > 0, f"{key} hits {actors[wall]['name']} at {np.argmin(clear)}")
            margin = min(margin, float(np.min(clear)))
    summary["least_axis_gap"] = round(margin, 4)
    pins = 0
    for seam in book["seams"]:
        child = seam["child"]
        a = parts[child]
        b = parts[roles[child]["socket"]]
        x = a.at + a.angles @ seam["anchor"]
        if "other" in seam:
            x = (x + b.at + b.angles @ seam["other"]) / 2.
        for side in (a, b):
            local = np.einsum("nji,nj->ni", side.angles, x - side.at)
            for q in np.unique(local.round(3), axis=0):
                require(side.inside(q), f"{child} pin outside emitted {side.name} at {q}")
            pins += len(local)
    summary["pin_keys"] = pins
    for key, face in book["parts"].items():
        if face.get("mate"):
            left, right = parts[key], parts[face["mate"]]
            require(np.allclose(sorted_rows(left.points), sorted_rows(right.points*[1,1,-1]),
                                atol=0.0002), f"{key} asymmetric mesh")
    for pad in book.get("contacts", []):
        source = parts[pad["part"]]
        target = parts[pad["target"]]
        sign = np.sign(pad["face"][1])
        edge = source.pad(sign)
        interval = slice(pad["first"], pad["last"]+1)
        normal = source.at[interval, 1] - target.at[interval, 1]
        error = np.max(np.abs(normal*sign + edge - target.half[1]))
        summary[pad["part"]] = round(float(error), 4)
        require(error < (0.48 if flat else 0.31), f"{source.name} misses handle by {error}")
        require(np.allclose(source.at[interval, 0], target.at[interval, 0]), "Grip slips")
    if book.get("contacts"):
        check_payload(parts, book, summary)
    if "Hull" in parts:
        check_floor(parts, summary)
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folders", type=Path, nargs="+")
    for path in parser.parse_args().folders:
        print(path, json.dumps(check(path)), flush=True)

"""Independent geometry checks. No calls into the generator or its validators."""
from math import dist, inf
import numpy as np
from audit import blocked, round_hit


def score_motion(profile, data):
    # The input consists of raw proposed tracks, including refused ones.
    dim = 2 if profile == "Planar" else 3
    walls = {key: (np.array(at[:dim]), np.array(size[:dim])) for key, at, size in data["walls"]}
    parts = {key: (np.array(path)[:, :dim], np.array(h[:dim]), circle)
             for key, h, circle, path in data["paths"]}
    first = (inf, "")
    for name, (path, extent, circle) in parts.items():
        if circle:
            extent = np.full(dim, extent[0])
        left, right = path.min(0)-extent, path.max(0)+extent
        for label, (at, half) in walls.items():
            if np.any(left > at+half) or np.any(right < at-half):
                continue
            pad = -1e-5 if label in ("Mud", "Lagoon") and name.endswith(" Toe") else 0
            for i in blocked(path, extent, at, half+pad):
                if not circle or round_hit(path[i], path[i+1], extent[0], at, half):
                    first = min(first, (i, f"{name} / {label}"))
                    break
    if first[0] < inf:
        return f"{first[1]} at {first[0]}"
    if "key" in parts:
        grip, half, _ = parts["handle"]
        load, size, _ = parts["key"]
        if load[0, 0] <= size[0] or load[-1, 0] >= -size[0]:
            return "incomplete crossing"
        if not np.allclose(grip-load, grip[0]-load[0], atol=1.e-4):
            return "detached handle"
        for jaw, sign in [("upper.tip", 1), ("lower.tip", -1)]:
            poses, h, _ = parts[jaw]
            offset = np.zeros(dim)
            offset[1] = sign*(h[1]+half[1])
            if not np.allclose(poses[70:239] - grip[70:239], offset, atol=1e-4):
                return "jaw separation"
        return ""
    hull = parts["Hull"][0]
    if hull[0, 0] > -2.49 or hull[-1, 0] < 2.49:
        return "incomplete walk"
    c, h = walls["Mud" if profile == "Crawler" else "Lagoon"]
    contact = np.zeros(len(hull)-1, dtype=bool)
    for name, (path, half, _) in parts.items():
        if name.endswith(" Toe"):
            floor = abs(path[:, 1]-half[1]-c[1]-h[1]) < 1e-5
            inside = (abs(path[:, [0, 2]]-c[[0, 2]])+half[[0, 2]] <= h[[0, 2]]).all(axis=1)
            still = np.linalg.norm(np.diff(path, axis=0), axis=1) < 1e-4
            contact |= (floor & inside)[:-1] & (floor & inside)[1:] & still
    return "" if contact.all() else "lost footing"


def score_family(spec):
    """Reconstruct filled rectangles directly from the authored faces.

    Each rectangle is described by its two corners at pulse 0 and pulse 1.
    Reach varies independently. A vertical grip's swept rectangle is exact.
    """
    parts = {part["id"]: part for part in spec["parts"]}
    maximum = 80 if spec["action"] == "Lift" else 40
    habitat = spec["habitat"]
    boxes = {}

    def solid(part):
        i = part["id"]
        if i in boxes:
            return boxes[i]
        size = np.array([part["width"], part["height"]], float)
        parent = part["parent"]
        if parent is None:
            corner = np.array([[-size[0]/2, -166.]]*2)
        else:
            lo, hi = solid(parts[parent])
            corner = (lo+hi-size)/2
            face = part["socket"]
            axis = int(face in ("Top", "Bottom"))
            side = face in ("Top", "Right")
            corner[:, 1 if axis == 0 and face != "Front" else 0] += part["offset"]
            if face != "Front":
                travel = {"Pulse": part["pulse"], "Reach": 80, "Fixed": 0}[part["joint"]]
                depth = np.array([8+travel, 8 if part["joint"] == "Pulse" else 8+travel])
                corner[:, axis] = hi[:, axis]-depth if side else lo[:, axis]+depth-size[axis]
        boxes[i] = (corner, corner+size)
        return boxes[i]

    for p in parts.values():
        solid(p)
    eye, = [i for i, p in parts.items() if p["role"] == "Eye"]
    arm, = [i for i, p in parts.items() if p["role"] == "Grip"]
    tip = (boxes[arm][0][0]+boxes[arm][1][0])/2
    tip[1] = boxes[arm][1][0, 1]+11
    obstacle_y = tip[1]+72
    left, right = tip[0]+habitat["shift"]+np.array([-1, 1])*habitat["gap"]
    walls = [(np.array([edge+s*61, obstacle_y]), np.array([61., 6.])) for edge, s in ((left, -1),(right, 1))]
    for change in (0, 6):
        target = [tip[0], tip[1]+habitat["target"]+change, 70]
        for pupil in sum(boxes[eye])/2:
            if dist([*pupil, 50], target) > spec["range"]:
                return "unseen seed"
    track = np.array([tip, tip+[0., maximum]])
    if track[1, 1]+12 > 190:
        return "receiver outside"
    for wall, half in walls:
        if len(blocked(track, np.array([12.,12.]), wall, half)):
            return "cargo / arch"
    for i, (lo, hi) in boxes.items():
        p = parts[i]
        parent = p["parent"]
        half = (hi[0]-lo[0])/2
        mid = (lo+hi)/2
        if parent:
            a,b = boxes[parent]
            if i == eye:
                if not ((lo >= a).all() and (hi <= b).all()):
                    return "eye outside"
            else:
                axis = int(p["socket"] in ("Top", "Bottom"))
                if i == arm and ((lo[:,0] < a[:,0]).any() or (hi[:,0] > b[:,0]).any()):
                    return "unsupported grip"
                rolled = np.minimum(b,hi)-np.maximum(a,lo)
                if rolled[:,axis].min() < 8 or rolled[:,1-axis].min() < 12:
                    return "moving seam"
                if i == arm and np.min(np.minimum(b,hi+[0,80])-np.maximum(a,lo+[0,80])) < 8:
                    return "open grip seam"
                if i == arm and min(hi[0,1]-lo[0,1],b[0,1]-a[0,1]) < 90:
                    return "no retracted bearing"
        if i == arm:
            mid[1,1] += maximum
        if (mid[:,1]-half[1]).min() < -166 or (mid[:,1]+half[1]).max() > 190 or abs(mid[:,0]).max()+half[0] > 320:
            return "leaves stage"
        if any(len(blocked(mid, half, wall, extent)) for wall, extent in walls):
            return f"{i} / arch"
        if i != arm and len(blocked(mid, half, track.mean(0), np.array([12.,12.+maximum/2]))):
            return f"{i} / seed"
        for j, (a,b) in boxes.items():
            if j == i or parent == j or parts[j]["parent"] == i or {i,j} == {eye,arm}:
                continue
            if j == arm:
                continue
            if len(blocked(mid - (a+b)/2, half, np.zeros(2), (b[0]-a[0])/2 - 1.e-6)):
                return f"{i} / {j}"
    # The central eye needs an unobscured aperture on its host face.
    face = parts[parts[eye]["parent"]]
    h, w = face["height"], face["width"]
    marks = {"Twin": [(0, y*h, .29*w, .08*h) for y in (-.17, .17)],
             "Chevron": [(x*w,y*h,.115*w,.115*h) for x,y in [(-.08,.2),(.08,0),(-.08,-.2)]],
             "Plain": [], "Band": [(0,0,.3*w,.105*h)]}
    for x,y,u,v in marks[face["pattern"]]:
        if abs(parts[eye]["offset"]-x)<u+parts[eye]["width"]/2 and abs(y)<v+parts[eye]["height"]/2:
            return "obscured marking"
    return ""

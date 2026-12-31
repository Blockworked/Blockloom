"""Measure ink on the actual frontmost triangles, cell faces or sprite in socket coordinates."""
import numpy as np
from audit import require


def visible(part, xs, ys, side):
    tex = part.proof.get("image")
    if part.flat:
        u = np.floor(part.centres[0]+xs/part.step[0]).astype(int)
        v = np.floor(part.centres[1]-ys/part.step[1]).astype(int)
        return tex[np.ix_(v, u)] * part.mask[np.ix_(v, u)][:, :, None]

    depth = np.full((len(ys), len(xs)), -np.inf)
    colour = np.zeros(depth.shape+(3,))
    triangles = part.mesh.copy()
    triangles[:, :, 2] *= side
    paint = np.concatenate(part.proof["paint"])
    a, b, c = triangles.transpose(1, 0, 2)
    u, v = b-a, c-a
    det = u[:, 0]*v[:, 1]-u[:, 1]*v[:, 0]
    start, stop = triangles.min(axis=1), triangles.max(axis=1)
    # Sample points that no nearer triangle has covered. Both sides use the same chart.
    for i in np.where(abs(det) > 1e-10)[0]:
        x0, y0 = np.searchsorted(xs, start[i, 0]), np.searchsorted(ys, start[i, 1])
        x1, y1 = np.searchsorted(xs, stop[i, 0], "right"), np.searchsorted(ys, stop[i, 1], "right")
        if x0 == x1 or y0 == y1:
            continue
        x = xs[x0:x1][None, :] - a[i, 0]
        y = ys[y0:y1][:, None] - a[i, 1]
        s, t = (x*v[i, 1]-y*v[i, 0])/det[i], (y*u[i, 0]-x*u[i, 1])/det[i]
        z = a[i, 2] + s*u[i, 2] + t*v[i, 2]
        win = depth[y0:y1, x0:x1]
        keep = (s >= -1e-8) & (t >= -1e-8) & (s+t <= 1.00000001) & (z > win)
        if not keep.any():
            continue
        win[keep] = z[keep]
        if tex is not None:
            p, q, r = paint[i]
            uv = p + s[keep, None]*(q-p) + t[keep, None]*(r-p)
            col, row = (uv * [tex.shape[1], tex.shape[0]]).astype(int).T
            ink = tex[row, col]
        else:
            rgb = paint[i, 0]
            ink = 255*np.where(rgb < .0031308, 12.92*rgb, 1.055*rgb**(1/2.4)-.055)
        colour[y0:y1, x0:x1][keep] = ink
    return colour


def check_pattern(parts, book, summary):
    rate = [d for p in parts.values() for d in p.proof.get("density", [])]
    if rate:
        summary["axial_texels"] = np.round(np.percentile(rate, [0, 50, 95, 100]), 3).tolist()
        require(min(rate) > 2.495, "Low axial density")
    for key, look in book["parts"].items():
        if not look.get("stencil") or key not in ("wing", "Mantle"):
            continue
        poly = np.array(look["stencil"]["points"])
        lo, hi = poly.min(axis=0)-3, poly.max(axis=0)+3
        xs, ys = (np.arange(a+.14, b, .5) for a, b in zip(lo, hi))
        x, y = np.meshgrid(xs, ys)
        expected = np.zeros(x.shape, dtype=bool)
        for (a,b), (c,d) in zip(poly, np.roll(poly, 1, axis=0)):
            if b != d:
                expected ^= ((b>y) != (d>y)) & (x < (y-b)*(c-a)/(d-b)+a)
        require(look["stencil"]["locked"] and expected.any(), "Missing locked ink")
        masks = []
        for side, name in [(1, key), (-1, look.get("mate"))]:
            if name is None:
                continue
            r, g, b = visible(parts[name], xs, ys, side).astype(float).transpose(2,0,1)
            # Match the declared ink. A warm worn ridge can also look yellow.
            ink = np.array(look["stencil"]["ink"])
            colours = np.stack([r,g,b], axis=2)
            if parts[name].flat:
                chroma = colours/np.maximum(colours.max(axis=2, keepdims=True), 1)
                mark = (r > 118) & (abs(chroma - ink/ink.max()).max(axis=2) < .16)
            else:
                mark = abs(colours-ink).max(axis=2) <= 16
            masks.append(mark)
            area = mark.sum()/expected.sum()
            iou = (mark & expected).sum()/(mark | expected).sum()
            summary[name+"_ink_ratio"] = round(float(area), 4)
            summary[name+"_iou"] = round(float(iou), 4)
            minimum = .68 if book["profile"] == "Cubic" else .90
            require(iou >= minimum, f"{name} ink overlap {iou:.3f} below {minimum}")
        if len(masks) > 1:
            mismatch = (masks[0] != masks[1]).sum()/expected.sum()
            summary["wing_disagreement"] = round(float(mismatch), 5)
            require(mismatch < .01, f"Different ink on mirror {mismatch:.4f}")

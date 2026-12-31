"""Check the exported vertices and grip motion without using the kit's section bounds."""
import numpy as np
from audit import require


def departures(body):
    # Each vertex travels on an arc between two orientations.
    delta = np.einsum("nij,nij->n", body.angles[1:], body.angles[:-1])
    theta = np.arccos(np.clip((delta-1)*.5, -1, 1))
    radius = np.linalg.norm(body.points, axis=1).max()
    return radius * (1 - np.cos(.5 * theta))


def gap(lo, hi, half, d):
    return np.maximum(-hi-half, lo-half)[..., :d].max(axis=-1)


def intervals(body, positions, half):
    d = 2 if body.flat else 3
    lo, hi = body.lo-positions, body.hi-positions
    sag = departures(body)
    result = gap(np.minimum(lo[1:], lo[:-1]), np.maximum(hi[1:], hi[:-1]), half, d) - sag
    if body.mesh is None:
        return result
    # Tighten only a possible overlap. Use triangle bounds in the moving cargo frame.
    cache = {}
    rel = body.at - positions
    for t in np.where(result < 0.3)[0]:
        current = []
        for key in (t, t+1):
            matrix = body.angles[key]
            code = matrix.tobytes()
            if code not in cache:
                tri = body.mesh @ matrix.T
                if len(cache) > 16:
                    cache.clear()
                cache[code] = tri.min(axis=1), tri.max(axis=1)
            a, b = cache[code]
            current.append((a+rel[key], b+rel[key]))
        (a, b), (c, e) = current
        result[t] = gap(np.minimum(a, c), np.maximum(b, e), half, d).min() - sag[t]
    return result


def check_payload(parts, book, summary):
    pads = {p["part"] for p in book["contacts"]}
    for name in ["handle", "key"]:
        load = parts[name]
        minimum = float("inf")
        for key, body in parts.items():
            if key in ("key", "handle"):
                continue
            g = intervals(body, load.at, load.half)
            t = int(g.argmin())
            limit = -.10 if name == "handle" and key in pads else 0.
            require(g[t] > limit, f"{key} may clip {name} near {t}, gap {g[t]:.3f}")
            minimum = min(float(g[t]), minimum)
        summary[name+"_lower_bound"] = round(minimum, 5)
    upper, lower = parts["upper.tip"], parts["lower.tip"]
    if "upper.tip" in pads and "lower.tip" in pads:
        low, high = upper.lo[:, 1], lower.hi[:, 1]
        g = (np.minimum(low[1:], low[:-1]) - np.maximum(high[1:], high[:-1])
             - departures(upper) - departures(lower))
        require(g.min() > 0., f"Opposite jaws overlap near {g.argmin()}")
        summary["jaw_gap"] = round(float(g.min()), 4)


def check_floor(parts, summary):
    toes = np.array([p.lo[:, 1] for k, p in parts.items() if k.endswith("Toe")])
    require(len(toes) == 6, "A foot is missing")
    supports = (toes < .1).sum(axis=0)
    worst = min(float((np.minimum(p.lo[1:, 1], p.lo[:-1, 1])-departures(p)).min())
                for p in parts.values())
    require(worst > -.05, f"Floor penetration, bound {worst:.5f}")
    require(supports.min() >= 3 and (toes.max(axis=1) > 2).all(), "Inadequate stride")
    summary["floor"] = round(worst, 5)
    summary["minimum_supports"] = int(supports.min())

"""Positions of three bodies from another method, to hold the solver to.

Gragg, Bulirsch and Stoer's extrapolation with 40 digits, which shares
nothing with the solver here. Needs mpmath. Prints what `motion.rs` has
written down; `python3 reference.py` takes about a minute.
"""

from mpmath import mp, mpf, sqrt

mp.dps = 40
TOLERANCE = mpf(10) ** -28


def change(masses, y):
    n = len(masses)
    out = list(y[3 * n :]) + [mpf(0)] * (3 * n)
    for a in range(n):
        for b in range(a + 1, n):
            way = [y[3 * b + k] - y[3 * a + k] for k in range(3)]
            r2 = sum(w * w for w in way)
            cube = 1 / (r2 * sqrt(r2))
            for k in range(3):
                out[3 * n + 3 * a + k] += masses[b] * way[k] * cube
                out[3 * n + 3 * b + k] -= masses[a] * way[k] * cube
    return out


def midpoint(masses, y, first, span, parts):
    h = span / parts
    before, now = y, [a + h * b for a, b in zip(y, first)]
    for _ in range(parts - 1):
        slope = change(masses, now)
        before, now = now, [a + 2 * h * b for a, b in zip(before, slope)]
    slope = change(masses, now)
    return [(a + b + h * c) / 2 for a, b, c in zip(now, before, slope)]


def follow(masses, y, end):
    t, step = mpf(0), mpf("0.05")
    parts = [2 * k for k in range(1, 15)]
    while t < end:
        step = min(step, end - t)
        first = change(masses, y)
        table = []
        done = False
        for k, n in enumerate(parts):
            row = [midpoint(masses, y, first, step, n)]
            for j in range(1, k + 1):
                ratio = (mpf(n) / parts[k - j]) ** 2 - 1
                row.append([a + (a - b) / ratio for a, b in zip(row[j - 1], table[k - 1][j - 1])])
            table.append(row)
            if k > 2:
                off = max(abs(a - b) for a, b in zip(row[k], row[k - 1]))
                if off < TOLERANCE:
                    t, y, done = t + step, row[k], True
                    if k < 9:
                        step *= mpf("1.6")
                    elif k > 11:
                        step *= mpf("0.7")
                    break
        if not done:
            step /= 2
    return y


def show(name, masses, y, times):
    at = mpf(0)
    print(name)
    for end in times:
        y = follow(masses, y, mpf(end) - at)
        at = mpf(end)
        places = ", ".join(mp.nstr(v, 17) for v in y[: 3 * len(masses)])
        print(f"  {end}: [{places}]")


one = [mpf(1)] * 3
# The eight that three equal bodies chase each other round (Simo).
x, v = (mpf("0.97000436"), mpf("-0.24308753")), (mpf("-0.93240737"), mpf("-0.86473146"))
eight = [x[0], x[1], 0, -x[0], -x[1], 0, 0, 0, 0]
eight += [-v[0] / 2, -v[1] / 2, 0, -v[0] / 2, -v[1] / 2, 0, v[0], v[1], 0]
show("eight", one, [mpf(c) for c in eight], ["2.5", "6.5"])
# Burrau's, with masses 3, 4 and 5 at rest, which comes to very close passes.
burrau = [1, 3, 0, -2, -1, 0, 1, -1, 0] + [0] * 9
show("burrau", [mpf(3), mpf(4), mpf(5)], [mpf(c) for c in burrau], ["2", "5", "10"])
# A moon that its sun pulls away from its planet.
far = [0, 0, 0, 10, 0, 0, "10.3", 0, "0.05"] + [0, 0, 0, 0, "0.1", "10", 0, "1.7", "11.5"]
show("moon", [mpf(1000), mpf(1), mpf("0.01")], [mpf(c) for c in far], ["1", "6"])

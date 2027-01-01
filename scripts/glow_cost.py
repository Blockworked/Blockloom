#!/usr/bin/env python3
"""What luminous bodies cost a frame on this machine's GPU.

Builds the same night scene with and without its glows, for 1, 8 and 64
bodies and for 1, 2 and 8 places that they light, then plays the two builds
in turns. Each pair of runs is warmed up first, and the difference is taken
pair by pair. The first run of each build is also timed from cold.

    just build && python3 scripts/glow_cost.py [--pairs 5] [--seconds 5]

Study 554 allows 8 bodies 0.5 ms of GPU and 0.25 ms of CPU at p95, in a
picture of 2560x1440. A desktop that tiles or shrinks windows gives less, so
the size that was drawn is printed. Results go to
tests/perf/<label>/glows.json.
"""
import argparse
import json
import math
import os
import pathlib
import platform
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from ember_world import Maker, num, sky  # noqa: E402
from perf import RESULTS, release_shell  # noqa: E402
from smoke import Shell, actors  # noqa: E402

CASES = [(1, 1), (1, 2), (8, 1), (8, 2), (8, 8), (64, 2)]


def scene(shell, work, bodies, places, glowing):
    """`bodies` balls in the sky over `places` slabs of ground, with a camera that sees them all."""
    name = f"glows-{bodies}-{places}-{'on' if glowing else 'off'}"
    make = Maker(shell)
    make.run("create-project", name=name, location=str(work), mode="ThreeD")
    for actor in actors(shell.run("sync-status")["state"]):
        make.run("remove-actor", actorId=actor["id"])
    sky(make)
    rows = math.ceil(math.sqrt(bodies))
    for i in range(bodies):
        across, up = (i % rows + 0.5) / rows - 0.5, (i // rows + 0.5) / rows
        at = [across * 900, 120 + up * 420, -800]
        ball = make.actor(f"Body {i}", {"shape": "Sphere", "color": "#8A7468", "radius": 240 / rows}, at)
        surface = {"component": "Material", "material": {"roughness": 1.0}}
        make.run("add-actor-component", actorId=ball, component=surface)
        if glowing:
            glow = make.run("add-glow", actorId=ball, kind=("impact", "fissure")[i % 2], at=[0, 180])["glow"]
            make.run("edit-glow", actorId=ball, glow=glow, change={"half_life": 0, "nits": 40000})
            make.run("set-property", target=f"actor:{ball}/LuminousBody", path="body.period", value=600)
    for i in range(places):
        x, z = (i % 4 - min(places - 1, 3) / 2) * 14, -14 - i // 4 * 14
        ground = make.box(f"Ground {i}", "#8C867E", [x, -0.5, z], [13, 1, 13])
        make.box(f"Stone {i}", "#8C867E", [x, 1, z], [1, 2, 1])
        if glowing:
            site = {"component": "GlowSite", "site": {"radius": 8.0, "shadows": True}}
            make.run("add-actor-component", actorId=ground, component=site)
    eye = make.box("Eye", "#808080", [0, 6, 16], [0.2, 0.2, 0.2])
    make.hide(eye)
    make.strand(eye, {"type": "WhenStarted"}, {"type": "AttachComponent", "component": "Camera"},
                {"type": "SetCameraView", "view": "FirstPerson"}, {"type": "SetCameraPitch", "degrees": num(10)})
    make.run("save-project")
    out = work / f"build-{name}"
    shell.run(f'build-game path="{out}" fast=false')
    shell.run("close-project")
    folder = next(p for p in out.iterdir() if p.is_dir())
    return next(p for p in folder.iterdir() if p.is_file() and os.access(p, os.X_OK) and p.suffix in ("", ".exe"))


def sample(exe, env, size, seconds, warmup, timeout):
    with tempfile.TemporaryDirectory() as where:
        summary = pathlib.Path(where) / "profile.json"
        run = dict(env, BLOCKLOOM_PROFILE_SECONDS=str(seconds), BLOCKLOOM_PROFILE_WARMUP=str(warmup),
                   BLOCKLOOM_PROFILE_SIZE=size, BLOCKLOOM_PROFILE_PASSES="0", BLOCKLOOM_PROFILE_OUT=str(summary))
        with open(pathlib.Path(where) / "log", "w") as log:
            subprocess.run([str(exe)], env=run, stdout=log, stderr=subprocess.STDOUT, timeout=timeout, check=True)
        return json.loads(summary.read_text())


def extra(pairs, what, key):
    """What the glows add, as the median over the pairs of runs, or nothing where it isn't measured."""
    found = [on[what][key] - off[what][key] for on, off in pairs if on.get(what) and off.get(what)]
    return statistics.median(found) if found else None


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("cases", nargs="*", help="bodies:places, such as 8:2")
    parser.add_argument("--label", default=platform.node() or "machine")
    parser.add_argument("--pairs", type=int, default=5)
    parser.add_argument("--seconds", type=float, default=5.0)
    parser.add_argument("--warmup", type=float, default=3.0)
    parser.add_argument("--size", default="2560x1440")
    parser.add_argument("--timeout", type=float, default=600.0)
    parser.add_argument("--shell", type=pathlib.Path)
    args = parser.parse_args()
    exe = args.shell or release_shell()[0]
    if exe is None:
        sys.exit("No blockloom-shell: run `just build` first, or pass --shell.")
    cases = [tuple(map(int, c.split(":"))) for c in args.cases] or CASES
    rows = []
    with tempfile.TemporaryDirectory(prefix="blockloom-glows-") as made:
        work = pathlib.Path(made)
        env = dict(os.environ)
        env.setdefault("BLOCKLOOM_DATA_DIR", str(work / "data"))
        shell = Shell(exe, False, env)
        try:
            for bodies, places in cases:
                on, off = (scene(shell, work, bodies, places, glowing) for glowing in (True, False))
                run = lambda exe, warmup=args.warmup: sample(exe, env, args.size, args.seconds, warmup, args.timeout)
                cold = (run(on, 0), run(off, 0))
                # Each goes first as often as the other, so that heat and clocks even out.
                pairs = []
                for i in range(args.pairs):
                    order = [(on, 0), (off, 1)][:: 1 if i % 2 == 0 else -1]
                    got = {which: run(exe) for exe, which in order}
                    pairs.append((got[0], got[1]))
                row = {"bodies": bodies, "places": places, "pairs": pairs, "cold": cold}
                row["extra"] = {
                    what: {key: extra(pairs, what, key) for key in ("p50", "p95")}
                    for what in ("frame_ms", "gpu_ms", "main_ms", "fixed_ms")
                }
                row["cold_worst"] = [c["frame_ms"]["max"] for c in cold]
                rows.append(row)
                said = ", ".join(
                    f"{what[:-3]} {got['p50']:+.3f} / {got['p95']:+.3f}"
                    for what, got in row["extra"].items() if got["p50"] is not None
                )
                print(f"{bodies:>3} bodies, {places} places, extra ms at p50 / p95: {said}; "
                      f"worst cold frame {row['cold_worst'][0]:.1f}, without {row['cold_worst'][1]:.1f}", flush=True)
        finally:
            shell.close()
    target = RESULTS / args.label
    target.mkdir(parents=True, exist_ok=True)
    (target / "glows.json").write_text(json.dumps(rows, indent=1) + "\n")
    first = rows[0]["pairs"][0][0]
    print(f"{first['resolution']} on {(first.get('adapter') or {}).get('name')}, in {target / 'glows.json'}")


if __name__ == "__main__":
    main()

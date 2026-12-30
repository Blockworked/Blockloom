#!/usr/bin/env python3
"""Measure V and R to the first accepted water reading on a private display."""
import argparse
import json
import math
from pathlib import Path
import random
import subprocess
import tempfile
import time

from Xlib import X, XK, display
from Xlib.ext import xtest
from material_display import private_display, trials, window


def sensors(w):
    g = w.get_geometry()
    scale = min(g.width / 896, g.height / 504)
    px, py = round(g.width / 2 - 210 * scale), round(g.height - 49 * scale)

    def active():
        b, green, red = w.get_image(px, py, 1, 1, X.ZPixmap, 0xffffffff).data[:3]
        if b > 140 and green > 70 and red < 70:
            return True
        if 25 < b < 90 and green < 65 and red < 50:
            return False
        return None

    x, y = round(g.width / 2 + 258 * scale), round(62 * scale)

    def wet():
        b, green, red = w.get_image(x, y, 1, 1, X.ZPixmap, 0xffffffff).data[:3]
        if 109 <= b <= 128 and 74 <= green <= 96 and red < 32:
            return True
        if 40 <= b <= 55 and 22 <= green <= 43 and red < 26:
            return False
        return None

    return active, wet


def response(x, w, count, seed):
    keys = [x.keysym_to_keycode(XK.string_to_keysym(k)) for k in ("v", "r")]
    button, wet = sensors(w)
    until = time.monotonic() + 30
    while button() is not False or wet() is not False:
        if time.monotonic() > until:
            raise RuntimeError("Cannot locate the dry meter and closed valve in Sluice yard")
        time.sleep(.05)
    time.sleep(3)
    durations = []
    feedback = []
    rand = random.Random(seed)
    for i in range(count + 10):
        expected = i % 2 == 0
        key = keys[i % 2]
        if button() != (not expected) or wet() != (not expected):
            raise RuntimeError(f"Valve or water changed without input before press {i}")
        start = time.monotonic_ns()
        xtest.fake_input(x, X.KeyPress, key)
        x.flush()
        try:
            meter = control = None
            while meter is None or control is None:
                if control is None and button() == expected:
                    control = time.monotonic_ns() - start
                if meter is None and wet() == expected:
                    meter = time.monotonic_ns() - start
                if time.monotonic_ns() - start > 2_000_000_000:
                    raise RuntimeError(f"Missing response to press {i} after two seconds, button={control}, meter={meter}")
                if meter is None or control is None:
                    time.sleep(.0005)
        finally:
            xtest.fake_input(x, X.KeyRelease, key)
            x.sync()
        if i >= 10:
            durations.append(meter)
            feedback.append(control)
        time.sleep(.04 + .025 * rand.random())
    return durations, feedback


def run(exe, packs, name, n, trial, output, x, seat):
    with tempfile.TemporaryDirectory() as home:
        env = dict(seat, BLOCKLOOM_DATA_DIR=home, BLOCKLOOM_SERVER="direct")
        env.pop("BLOCKLOOM_PROFILE_SECONDS", None)
        log_path = output / f"{trial}-{name}.log"
        if log_path.exists():
            log_path.rename(log_path.with_name(log_path.name + ".partial-" + str(time.time_ns())))
        with log_path.open("w") as log:
            with subprocess.Popen([exe, "--play", packs / f"{name}.pack"], env=env,
                                  stdout=log, stderr=subprocess.STDOUT) as player:
                try:
                    w = window(x, player)
                    times, feedback = response(x, w, n, trial)
                    shape = w.get_geometry()
                except Exception as why:
                    print(str(why), file=log, flush=True)
                    raise
                finally:
                    player.terminate()
        ordered = sorted(times)
        return dict(label=name, trial=trial, ns=times, control_ns=feedback, size=[shape.width, shape.height],
                    ms=[ordered[math.ceil(n * p / 100) - 1] / 1e6 for p in [50, 95, 99]])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("player", type=Path)
    parser.add_argument("packs", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--count", type=int, default=250)
    parser.add_argument("--runs", type=int, default=4)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--adapter", default="", help="require an adapter name substring")
    args = parser.parse_args()
    if args.count < 1 or args.runs < 1:
        parser.error("Empty run: choose positive trial and press counts")
    if not args.resume:
        args.out.mkdir()
    path = args.out / "interactions.jsonl"
    done, order = trials(path, args.resume, args.runs, dict(count=args.count, adapter=args.adapter),
                         args.player, args.packs, [Path(__file__), Path(__file__).with_name("material_display.py")])
    if not order:
        return
    size = done[0]["size"] if done else None
    with private_display(args.out) as seat, path.open("a") as stream:
        x = display.Display(seat["DISPLAY"])
        for trial, name in order:
            row = run(args.player.resolve(), args.packs.resolve(), name,
                      args.count, trial, args.out, x, seat)
            log = (args.out / f"{trial}-{name}.log").read_text(errors="replace")
            if args.adapter and not any("AdapterInfo" in line and
                                        args.adapter.lower() in line.lower()
                                        for line in log.splitlines()):
                raise RuntimeError(f"Wrong adapter: inspect {trial}-{name}.log")
            if size and row["size"] != size:
                raise RuntimeError("Window size changed between trials")
            size = row["size"]
            print(json.dumps(row), file=stream, flush=True)
            print(trial, name, row["ms"], flush=True)
        x.close()


if __name__ == "__main__":
    main()

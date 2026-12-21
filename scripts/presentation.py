#!/usr/bin/env python3
"""Measure native input, rendering and compositor output on a private Linux display."""

import argparse
from contextlib import contextmanager
from itertools import product
import json
from math import ceil
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

from PIL import Image, ImageChops


ROUTES = ("direct", "solo", "lan", "shaped", "loss")
NS = 1_000_000_000
clock = time.monotonic_ns


def wait_for(process, condition, log, timeout=60):
    end = time.monotonic() + timeout
    while not condition():
        if process.poll() is not None or time.monotonic() > end:
            raise RuntimeError(f"Startup failed or timed out. Check {log}")
        time.sleep(0.05)


@contextmanager
def display(out):
    # Never inherit a seat or inject keys on the user's display.
    with tempfile.TemporaryDirectory(prefix="loom-display-") as tmp:
        root = Path(tmp)
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SWAYSOCK",
                     "I3SOCK", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(name, None)
        audio = root / "asound.conf"
        audio.write_text("pcm.!default { type null }\n")
        env.update(ALSA_CONFIG_PATH=str(audio), XDG_RUNTIME_DIR=tmp, WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1",
                   WLR_LIBINPUT_NO_DEVICES="1", BLOCKLOOM_DATA_DIR=tmp)
        config = root / "config"
        config.write_text("output HEADLESS-1 mode 960x540@60Hz\ndefault_border none\n"
                          "seat seat0 fallback true\nxwayland force\n"
                          'exec printenv DISPLAY WAYLAND_DISPLAY > "$XDG_RUNTIME_DIR/displays"\n')
        path = root / "displays"
        log = out / "sway.log"
        with log.open("w") as stream:
            server = subprocess.Popen(["dbus-run-session", "--", "sway", "--unsupported-gpu",
                                       "-c", str(config)], start_new_session=True, env=env,
                                      stdout=stream, stderr=subprocess.STDOUT)
        try:
            wait_for(server, lambda: path.exists() and len(path.read_text().split()) == 2, log)
            x, wayland = path.read_text().split()
            if not x.startswith(":") or not (root / wayland).is_socket():
                raise RuntimeError("Private compositor did not start")
            env.update(DISPLAY=x, WAYLAND_DISPLAY=wayland)
            yield env
        finally:
            if server.poll() is None:
                os.killpg(server.pid, signal.SIGTERM)
            server.wait(timeout=10)


def presentation_time(trace, observed):
    # grim uses ext-image-copy-capture or the older wlr-screencopy protocol.
    stamps = re.findall(rb"(?:ext_image_copy_capture_frame_v1[#@]\d+\.presentation_time|"
                        rb"zwlr_screencopy_frame_v1[#@]\d+\.ready)"
                        rb"\((\d+), (\d+), (\d+)\)", trace)
    if len(stamps) != 1:
        raise RuntimeError("Missing compositor timestamp: use grim with Wayland client tracing")
    hi, lo, ns = map(int, stamps[0])
    presented = ((hi << 32) | lo) * NS + ns
    if not 0 <= observed - presented <= 3 * NS or ns >= NS:
        raise RuntimeError("Incompatible capture clock: use a monotonic compositor")
    return presented


def capture(env):
    frame = subprocess.run(["grim", "-t", "ppm", "-g", "0,0 960x300", "-"],
                           timeout=3, env=dict(env, WAYLAND_DEBUG="client"),
                           capture_output=True, check=True)
    observed = clock()
    presented = presentation_time(frame.stderr, observed)
    raw = frame.stdout
    header = b"P6\n960 300\n255\n"
    if not raw.startswith(header):
        raise RuntimeError("Unexpected compositor output size")
    rgb = Image.frombytes("RGB", (960, 300), raw[len(header):])
    # Only the runner is magenta. Ignore partially covered edge pixels.
    mask = ImageChops.subtract(rgb.getchannel("R"), rgb.getchannel("G"))
    box = mask.point(lambda p: 255 if p > 130 else 0).getbbox()
    if box is None or not 65 <= box[2] - box[0] <= 75:
        raise RuntimeError(f"Could not identify the runner on the private display ({box})")
    return observed, (box[0] + box[2]) / 2, -box[3], presented


def key(env, action, name):
    subprocess.run(["xdotool", action, "--delay", "0", name], env=env, check=True, timeout=3)


def settled(env, log, deck):
    # A wall-clock rest alone can end mid-brake if the game stalls.
    deadline = time.monotonic() + 5
    with log.open("rb") as stream:
        while time.monotonic() < deadline:
            _, x, y, _ = capture(env)
            stream.seek(max(0, os.fstat(stream.fileno()).st_size - 4096))
            draws = [line.split() for line in stream.read().splitlines()
                     if line.startswith(b"092 draw ")]
            if len(draws) < 6 or len(draws[-1]) != 7:
                continue
            positions = [float(f[4]) for f in draws[-6:]]
            if any(abs(float(f[5]) - 93) > 0.05 for f in draws[-6:]) or y != -267:
                continue
            if deck or (max(positions) - min(positions) < 0.01
                        and abs(x - 480 - positions[-1]) <= 1):
                return x, y
    raise RuntimeError(f"Runner did not settle. Check {log}")


def pulse(env, log, kind, index):
    # Phase-shift the injection and use the current position to stay in view.
    x, y = settled(env, log, kind == "deck")
    jump = kind in ("jump", "deck")
    name = "space" if jump else ("a" if x > 480 else "d")
    sign = -1 if name == "a" else 1
    time.sleep(((index * 7) % 17) / 1000)
    start = clock()
    key(env, "keydown", name)
    samples = []
    hold = 0.6 if kind == "walk" else 0.1
    release = None
    try:
        while True:
            now, sx, sy, presented = capture(env)
            samples.append([now, sx, sy, presented])
            change = sy - y if jump else (sx - x) * sign
            if now - start >= hold * NS and change >= 1:
                release = clock()
                key(env, "keyup", name)
                break
            if now - start > 4 * NS:
                raise RuntimeError(f"No visible {kind} after {name} at ({x}, {y})")
    finally:
        if release is None:
            key(env, "keyup", name)
    visible, _, _, presented = next(s for s in samples
                                    if (s[2] - y if jump else (s[1] - x) * sign) >= 1)
    time.sleep(0.85 if jump else 0.18)
    return dict(kind=kind, key=name, start=start, release=release, visible=visible,
                presented=presented, baseline=[x, y], samples=samples)


def percentiles(values):
    values = sorted(values)
    return [round(values[ceil(len(values) * p / 100) - 1], 2) for p in (50, 95)]


def report(log, pulses):
    frames, keys, submits, rtts = [], [], {}, []
    adapter = None
    ready = False
    for line in log.read_text(errors="replace").splitlines():
        if not line.startswith("092 "):
            continue
        _, event, *data = line.split()
        if event == "ready":
            ready = True
        elif event == "adapter":
            adapter = " ".join(data)
        elif event == "draw":
            n, t, x, y, gpu = data
            frames.append((int(n), int(t), float(x), float(y), float(gpu)))
        elif event == "key":
            keys.append((int(data[0]), int(data[1]), data[2]))
        elif event == "submit":
            submits[int(data[0])] = int(data[1])
        elif event == "rtt" and ready and int(data[0]) <= pulses[-1]["release"]:
            rtts.append(float(data[1]))
    if not adapter or "Cpu" in adapter or len(keys) != len(pulses):
        raise RuntimeError(f"Check {log} for adapter {adapter}, {len(keys)}/{len(pulses)} keys")
    for pulse, (frame, at, name) in zip(pulses, keys):
        axis = 3 if name == "space" else 2
        sign = -1 if name == "a" else 1
        start = pulse["start"]
        if pulse["key"] != name or not start <= at <= pulse["presented"] <= pulse["visible"]:
            raise RuntimeError(f"Input and capture disagree for {name} at {start}")
        base = next(f[axis] for f in reversed(frames) if f[0] < frame)
        # Ignore subpixel height corrections while a platform is moving.
        threshold = 0.5 if name == "space" else 0.01
        changed = next((f for f in frames if f[0] >= frame and
                        (f[axis] - base) * sign > threshold), None)
        if changed is None or submits[changed[0]] > pulse["presented"]:
            raise RuntimeError(f"Pixels moved before the matching frame was submitted at {start}")
        pulse.update(keyboard=at, draw=changed[1], submit=submits[changed[0]],
                     frames=changed[0] - frame + 1)
    active = [f for f in frames if pulses[0]["start"] <= f[1] <= pulses[-1]["release"]]
    if len(active) < 2:
        raise RuntimeError("Too few frames during input")
    fps = (len(active) - 1) * NS / (active[-1][1] - active[0][1])
    result = {"adapter": adapter, "fps": round(fps, 1)}
    result["frame_gap_ms"] = percentiles((b[1] - a[1]) / 1e6 for a, b in zip(active, active[1:]))
    gpu = [f[4] for f in active if f[4] >= 0]
    if gpu:
        result["gpu_ms"] = percentiles(gpu)
    gaps = [(b[0] - a[0]) / 1e6 for row in pulses
            for a, b in zip(row["samples"], row["samples"][1:])]
    if gaps:
        result["capture_gap_ms"] = percentiles(gaps)
    if pulses[0]["kind"] == "deck" and max(f[2] for f in frames) - min(f[2] for f in frames) < 20:
        raise RuntimeError("The rider never travelled with the platform")
    if rtts:
        result["rtt_ms"] = percentiles(rtts)
    for kind in sorted({p["kind"] for p in pulses}):
        rows = [p for p in pulses if p["kind"] == kind]
        result[kind] = {"n": len(rows), "frames": percentiles(p["frames"] for p in rows)}
        if kind == "walk":
            # Exclude onset and braking from the sustained motion rate.
            changed = duration = visible = sampled = 0
            for row in rows:
                held = [f for f in frames if row["draw"] + NS / 10 < f[1] <= row["release"]]
                if len(held) < 2:
                    raise RuntimeError("Too few held movement frames")
                changed += sum(abs(a[2] - b[2]) > 0.01 for a, b in zip(held, held[1:]))
                duration += held[-1][1] - held[0][1]
                seen = [s for s in row["samples"] if s[0] > row["visible"] + NS / 10]
                if len(seen) < 2:
                    raise RuntimeError("Too few held movement captures")
                visible += sum(a[1] != b[1] for a, b in zip(seen, seen[1:]))
                sampled += seen[-1][0] - seen[0][0]
            result[kind]["changed_per_s"] = round(changed * NS / duration, 1)
            result[kind]["observed_per_s"] = round(visible * NS / sampled, 1)
        for name, a, b in (("input_to_draw", "keyboard", "draw"),
                           ("draw_to_submit", "draw", "submit"),
                           ("submit_to_present", "submit", "presented"),
                           ("capture", "presented", "visible")):
            result[kind][name + "_ms"] = percentiles((p[b] - p[a]) / 1e6 for p in rows)
        for name in ("keyboard", "draw", "submit", "presented", "visible"):
            result[kind][name + "_ms"] = percentiles((p[name] - p["start"]) / 1e6 for p in rows)
    return result


def run(args, env, route, deck, out, mode, latency, pipeline):
    label = route + ("-deck" if deck else "")
    log = out / (label + ".log")
    game = dict(env, BLOCKLOOM_PRESENT_ROUTE=route, BLOCKLOOM_PRESENT_MODE=mode,
                BLOCKLOOM_PRESENT_LATENCY=str(latency), BLOCKLOOM_PRESENT_PIPELINE=pipeline,
                RUST_LOG="warn,bevy_render::view::window=info",
                BLOCKLOOM_SERVER="integrated" if route == "solo" else "direct")
    # Winit reads the XTest events from this compositor's own Xwayland.
    game.pop("WAYLAND_DISPLAY")
    game.pop("BLOCKLOOM_PRESENT_DECK", None)
    if deck:
        game["BLOCKLOOM_PRESENT_DECK"] = "1"
    with log.open("w") as stream:
        player = subprocess.Popen([args.binary, "desktop_presentation", "--ignored", "--nocapture"],
                                  env=game, stdout=stream, stderr=subprocess.STDOUT)
    try:
        wait_for(player, lambda: "092 ready" in log.read_text(errors="replace"), log)
        trace = log.read_text(errors="replace")
        if f"092 config {mode.title()} {latency} {pipeline}" not in trace:
            raise RuntimeError(f"Presentation settings did not match: check {log}")
        if "requested but not available. Falling back to" in trace:
            print(f"Skipping unsupported {mode} on this display. See {log}", flush=True)
            return False
        time.sleep(0.3)
        kinds = ["deck"] * args.jumps if deck else (
            ["move"] * args.presses + ["walk"] * args.walks + ["jump"] * args.jumps)
        pulses = []
        for i, kind in enumerate(kinds):
            pulses.append(pulse(env, log, kind, i))
            if (i + 1) % 50 == 0:
                print(f"{label}  {i+1}/{len(kinds)}", flush=True)
        key(env, "key", "Escape")
        if player.wait(timeout=45):
            raise RuntimeError(f"Player did not exit cleanly. Check {log}")
    finally:
        if player.poll() is None:
            player.kill()
            player.wait()
    path = out / (label + ".json")
    path.write_text(json.dumps(pulses))
    result = report(log, pulses)
    result.update(mode=mode, latency=latency, pipeline=pipeline)
    if route in ("lan", "shaped", "loss") and "rtt_ms" not in result:
        raise RuntimeError(f"No peer RTT in {log}")
    path.write_text(json.dumps(dict(summary=result, pulses=pulses)))
    print(label, json.dumps(result), flush=True)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="blockloom-runtime library test executable")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--routes", choices=ROUTES, nargs="+", default=ROUTES)
    parser.add_argument("--presses", type=int, default=200)
    parser.add_argument("--walks", type=int, default=7)
    parser.add_argument("--jumps", type=int, default=7)
    modes = ("fifo", "mailbox", "immediate")
    parser.add_argument("--mode", choices=modes, default="fifo")
    parser.add_argument("--latency", choices=(1, 2), type=int, default=2)
    parser.add_argument("--pipeline", choices=("on", "off"), default="on")
    parser.add_argument("--sweep", action="store_true", help="try all 12 presentation settings")
    args = parser.parse_args()
    if args.presses < 1 or args.walks < 0 or args.jumps < 0:
        parser.error("Use at least one press and nonnegative walk and jump counts")
    args.binary = args.binary.resolve(strict=True)
    args.out.mkdir(parents=True, exist_ok=True)
    with display(args.out) as env:
        configs = product(modes, (2, 1), ("on", "off")) if args.sweep else [
            (args.mode, args.latency, args.pipeline)]
        for mode, latency, pipeline in configs:
            out = args.out / f"{mode}-{latency}-{pipeline}" if args.sweep else args.out
            out.mkdir(exist_ok=True)
            for route in args.routes:
                if not run(args, env, route, False, out, mode, latency, pipeline):
                    break
                if args.jumps:
                    run(args, env, route, True, out, mode, latency, pipeline)


if __name__ == "__main__":
    main()

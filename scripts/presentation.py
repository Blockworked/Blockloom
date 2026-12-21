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
import shutil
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
def display(out, editor=False):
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
        mode = "1280x900" if editor else "960x540"
        config.write_text(f"output HEADLESS-1 mode {mode}@60Hz\ndefault_border none\n"
                          "seat seat0 fallback true\nxwayland force\n"
                          'exec printenv DISPLAY WAYLAND_DISPLAY SWAYSOCK > "$XDG_RUNTIME_DIR/displays"\n')
        path = root / "displays"
        log = out / "sway.log"
        with log.open("w") as stream:
            server = subprocess.Popen(["dbus-run-session", "--", "sway", "--unsupported-gpu",
                                       "-c", str(config)], start_new_session=True, env=env,
                                      stdout=stream, stderr=subprocess.STDOUT)
        try:
            wait_for(server, lambda: path.exists() and len(path.read_text().split()) == 3, log)
            x, wayland, socket = path.read_text().split()
            if (not x.startswith(":") or not (root / wayland).is_socket()
                    or Path(socket).parent != root or not Path(socket).is_socket()):
                raise RuntimeError("Private compositor did not start")
            env.update(DISPLAY=x, WAYLAND_DISPLAY=wayland, SWAYSOCK=socket)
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


def capture(env, editor=False):
    # Stay inside the 816 x 738 Game pane, clear of the inspector and swatches.
    area = "248,140 768x400" if editor else "0,0 960x300"
    frame = subprocess.run(["grim", "-t", "ppm", "-g", area, "-"],
                           timeout=3, env=dict(env, WAYLAND_DEBUG="client"),
                           capture_output=True, check=True)
    observed = clock()
    presented = presentation_time(frame.stderr, observed)
    raw = frame.stdout
    width, height = (768, 400) if editor else (960, 300)
    header = f"P6\n{width} {height}\n255\n".encode()
    if not raw.startswith(header):
        raise RuntimeError("Unexpected compositor output size")
    rgb = Image.frombytes("RGB", (width, height), raw[len(header):])
    # Only the runner is magenta. Ignore partially covered edge pixels.
    mask = ImageChops.subtract(rgb.getchannel("R"), rgb.getchannel("G"))
    box = mask.point(lambda p: 255 if p > 130 else 0).getbbox()
    if box is None or not 65 <= box[2] - box[0] <= 75 or not 170 <= box[3] - box[1] <= 190:
        raise RuntimeError(f"Could not identify the runner on the private display ({box})")
    return observed, (box[0] + box[2]) / 2, -box[3], presented


def key(env, action, name):
    subprocess.run(["xdotool", action, "--delay", "0", name], env=env, check=True, timeout=3)


def settled(env, log, deck, origin=None):
    center, ground = origin or (480, -267)
    # A wall-clock rest alone can end mid-brake if the game stalls.
    deadline = time.monotonic() + 5
    with log.open("rb") as stream:
        while time.monotonic() < deadline:
            _, x, y, _ = capture(env, origin is not None)
            stream.seek(max(0, os.fstat(stream.fileno()).st_size - 4096))
            draws = [line.split() for line in stream.read().splitlines()
                     if line.startswith(b"092 draw ")]
            if len(draws) < 6 or len(draws[-1]) != 7:
                continue
            positions = [float(f[4]) for f in draws[-6:]]
            if any(abs(float(f[5]) - 93) > 0.05 for f in draws[-6:]) or y != ground:
                continue
            if deck or (max(positions) - min(positions) < 0.01
                        and abs(x - center - positions[-1]) <= 1):
                return x, y
    raise RuntimeError(f"Runner did not settle. Check {log}")


def pulse(env, log, kind, index, origin=None):
    # Phase-shift the injection and use the current position to stay in view.
    x, y = settled(env, log, kind == "deck", origin)
    jump = kind in ("jump", "deck")
    name = "space" if jump else ("a" if x > (origin or (480,))[0] else "d")
    sign = -1 if name == "a" else 1
    time.sleep(((index * 7) % 17) / 1000)
    start = clock()
    key(env, "keydown", name)
    samples = []
    hold = 0.6 if kind == "walk" else 0.1
    release = None
    try:
        while True:
            now, sx, sy, presented = capture(env, origin is not None)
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
    pipe, streams, requests = [], [], []
    editor = None
    adapter = None
    ready = False
    for line in log.read_text(errors="replace").splitlines():
        if not line.startswith("092 "):
            continue
        _, event, *data = line.split()
        if event == "ready":
            ready = True
        elif event == "editor":
            if editor:
                raise RuntimeError("The editor restarted its runtime during the measurement")
            editor = data[0]
        elif event == "pipe" and data[1] in ("KeyA", "KeyD", "Space"):
            pipe.append((int(data[0]), data[1]))
        elif event == "request":
            requests.append(int(data[0]))
        elif event == "stream":
            streams.append(tuple(map(int, data)))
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
    if editor and len(pipe) != len(keys):
        raise RuntimeError(f"Missing or duplicate forwarded input in {log}")
    for i, (pulse, (frame, at, name)) in enumerate(zip(pulses, keys)):
        axis = 3 if name == "space" else 2
        sign = -1 if name == "a" else 1
        start = pulse["start"]
        if pulse["key"] != name or not start <= at <= pulse["presented"] <= pulse["visible"]:
            raise RuntimeError(f"Input and capture disagree for {name} at {start}")
        if editor:
            received, code = pipe[i]
            if code != {"a": "KeyA", "d": "KeyD", "space": "Space"}[name] or not start <= received <= at:
                raise RuntimeError(f"Incorrect forwarded {name} at {start}")
            pulse["pipe"] = received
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
    if editor:
        result["editor"] = editor
    if editor == "mjpeg":
        active_requests = [t for t in requests if pulses[0]["start"] <= t <= pulses[-1]["release"]]
        waits = [(t - encoded) / 1e6 for t, encoded in streams
                 if pulses[0]["start"] <= t <= pulses[-1]["visible"]]
        if not waits or min(waits) < 0 or not active_requests:
            raise RuntimeError("Missing or invalid MJPEG frame events")
        if len(active_requests) > 1:
            result["capture_interval_ms"] = percentiles(
                (b - a) / 1e6 for a, b in zip(active_requests, active_requests[1:]))
        result["encoded_to_stream_ms"] = percentiles(waits)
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
        if editor:
            result[kind]["pipe_ms"] = percentiles((p["pipe"] - p["start"]) / 1e6 for p in rows)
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


def disable_repeat(env):
    # A long render stall or walk can cross X11's repeat delay.
    import ctypes
    x11 = ctypes.CDLL("libX11.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    display = ctypes.c_void_p(x11.XOpenDisplay(env["DISPLAY"].encode()))
    if not display:
        raise RuntimeError("Could not connect to the private X server")
    x11.XAutoRepeatOff(display)
    x11.XCloseDisplay(display)


def editor_command(args, game, label, stream):
    # runtime_path() resolves beside the actual executable, including symlinks.
    root = Path(game["XDG_RUNTIME_DIR"])
    editor = root / "blockloom"
    if not editor.exists():
        shutil.copy2(args.editor, editor)
        child = root / "blockloom-runtime"
        child.write_text("""#!/bin/sh
unset BLOCKLOOM_PRESENT_FD
while [ "$#" -gt 0 ]; do
    if [ "$1" = "--frames-fd" ]; then export BLOCKLOOM_PRESENT_FD="$2"; fi
    shift
done
exec "$BLOCKLOOM_PRESENT_BINARY" editor_presentation --ignored --nocapture --quiet
""")
        child.chmod(0o700)
    game.update(BLOCKLOOM_PRESENT_PROJECT=str(root / label),
                BLOCKLOOM_PRESENT_BINARY=str(args.binary), BLOCKLOOM_GPUI_TRACE="1")
    game.pop("BLOCKLOOM_GPUI_MJPEG", None)
    if args.view == "mjpeg":
        game["BLOCKLOOM_GPUI_MJPEG"] = "1"
    subprocess.run([args.binary, "editor_presentation", "--ignored", "--nocapture"],
                   check=True, env=game, stdout=stream, stderr=subprocess.STDOUT, timeout=30)
    return [editor, "--project", game["BLOCKLOOM_PRESENT_PROJECT"]]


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
        command = (editor_command(args, game, label, stream) if args.editor else
                   [args.binary, "desktop_presentation", "--ignored", "--nocapture"])
        player = subprocess.Popen(command, env=game, start_new_session=True,
                                  stdout=stream, stderr=subprocess.STDOUT)
    try:
        if args.editor:
            wait_for(player, lambda: subprocess.run(
                ["xdotool", "search", "--onlyvisible", "--pid", str(player.pid)],
                env=env, capture_output=True).returncode == 0, log)
            disable_repeat(env)
            time.sleep(1)
            key(env, "key", "F5")
        wait_for(player, lambda: "092 ready" in log.read_text(errors="replace"), log)
        trace = log.read_text(errors="replace")
        if args.editor:
            if (f"092 editor {args.view}" not in trace or trace.count("092 editor ") != 1 or
                    (args.view == "native" and "X11 EGL imported" not in trace)):
                raise RuntimeError(f"Game view did not use {args.view}: check {log}")
        elif f"092 config {mode.title()} {latency} {pipeline}" not in trace:
            raise RuntimeError(f"Presentation settings did not match: check {log}")
        elif "requested but not available. Falling back to" in trace:
            print(f"Skipping unsupported {mode} on this display. See {log}", flush=True)
            return False
        time.sleep(0.3)
        origin = None
        if args.editor:
            _, center, ground, _ = capture(env, True)
            origin = (center, ground)
        kinds = ["deck"] * args.jumps if deck else (
            ["move"] * args.presses + ["walk"] * args.walks + ["jump"] * args.jumps)
        pulses = []
        for i, kind in enumerate(kinds):
            pulses.append(pulse(env, log, kind, i, origin))
            if (i + 1) % 50 == 0:
                print(f"{label}  {i+1}/{len(kinds)}", flush=True)
        if args.editor:
            subprocess.run(["swaymsg", "-q", f"[pid={player.pid}]", "kill"], env=env, check=True)
        else:
            key(env, "key", "Escape")
        if player.wait(timeout=45):
            raise RuntimeError(f"Player did not exit cleanly. Check {log}")
    finally:
        if player.poll() is None:
            os.killpg(player.pid, signal.SIGKILL)
            player.wait()
    path = out / (label + ".json")
    path.write_text(json.dumps(pulses))
    result = report(log, pulses)
    if args.editor:
        result.update(origin=origin)
    else:
        result.update(mode=mode, latency=latency, pipeline=pipeline)
    if route in ("lan", "shaped", "loss") and "rtt_ms" not in result:
        raise RuntimeError(f"No peer RTT in {log}")
    path.write_text(json.dumps(dict(summary=result, pulses=pulses)))
    print(label, json.dumps(result), flush=True)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="blockloom-runtime library test executable")
    parser.add_argument("--editor", type=Path, help="open the fixture in this GPUI editor")
    parser.add_argument("--view", choices=("native", "mjpeg"), default="native")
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
    if not args.editor and args.view != "native":
        parser.error("MJPEG requires --editor")
    if args.editor:
        args.editor = args.editor.resolve(strict=True)
        if args.sweep or (args.mode, args.latency, args.pipeline) != ("fifo", 2, "on"):
            parser.error("The editor controls its own presentation settings")
    with display(args.out, bool(args.editor)) as env:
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

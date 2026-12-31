"""Matched, stepped native captures on an empty private X11 display."""
import argparse
from copy import deepcopy
import json
import math
import os
from pathlib import Path
import shutil
import subprocess as sp
import time
from uuid import uuid4

import numpy as np
from PIL import ImageGrab

KEYS = "qwertyuiopasdfghjklzxcvbnm123456"
MODES = ("pbr", "view", "lit", "cosine")
SHOTS = ("sweep", "grazing", "shadow", "distance", "reflection", "pointer")


def bind(actor, i, action):
    def node(kind):
        return dict(id=uuid4().hex, kind=kind)
    actor.setdefault("strands", []).append(dict(
        id=uuid4().hex, x=(i % 8)*400, y=(i // 8)*250,
        instructions=[node(dict(type="WhenKeyPressed", key=KEYS[i])), node(action)]))


def number(v):
    return dict(kind="Number", value=v)


def make_pack(source, mode, shot):
    base = "lit" if mode == "cosine" or shot == "pointer" else mode
    if mode in ("dark", "repeat"):
        base = "pbr"
    pack = json.loads((source / f"{base}-0.pack").read_text())
    scene = pack["project"]["scenes"][0]
    world = scene["world"]
    actors = {a["name"]: a for a in scene["actors"]}
    for actor in actors.values():
        if shot != "pointer" or actor["name"] != "Brush":
            actor["strands"] = []
    if shot == "shadow":
        world["lighting"]["illuminance"] = 0
        actors["Rim"]["components"][-1]["light"]["intensity"] = 0
        if mode == "dark":
            actors["Sweep"]["components"][-1]["light"]["intensity"] = 0
        gate = deepcopy(actors["Backdrop"])
        gate.update(name="Shutter", id=uuid4().hex)
        gate["components"][1]["visual"]["size"] = [.52, 2.7, .1]
        scene["actors"].append(gate)
    if shot == "reflection":
        world["post"]["ssr"]["enabled"] = True
        floor = actors["Velvet"]["components"]
        floor[1]["visual"]["color"] = "#dddddd"
        surface = deepcopy(actors["Brush"]["components"][-1])
        if base == "pbr":
            lit = json.loads((source / "lit-0.pack").read_text())
            models = lit["project"]["scenes"][0]["actors"]
            brush = next(a for a in models if a["name"] == "Brush")
            surface = brush["components"][-1]
        surface["material"].pop("finishes", None)
        surface["material"].update(metallic=.92, roughness=.09)
        floor.append(surface)
    if shot == "pointer":
        return pack
    for i in range(len(KEYS)):
        u = i / (len(KEYS)-1)
        t = math.cos(math.pi*u)
        def move(a, x, y, z):
            bind(a, i, dict(type="GoTo", x=number(x), y=number(y), z=number(z)))
        z = 5.4
        if shot == "distance":
            z = 19 + u*4
        if shot == "reflection":
            z = 8.7
        move(actors["Dolly"], -.36*t, .85 if shot == "reflection" else 1.1, z)
        move(actors["Sweep"], 2.6*t, 1.7, 1.85)
        if shot == "shadow":
            move(gate, -1.55*t, 1.12, .94)
        if shot == "grazing":
            bind(actors["Brush"], i, dict(type="SetRotation", axis="Y", degrees=number(84 - 30*t*t)))
        bind(actors["Silk"], i, dict(type="SetRotation", axis="Y", degrees=number(40*t)))
    return pack


def check_match(source, shot):
    """Compare authored settings and actions without generated IDs."""
    settings = []
    palettes = []
    for mode in MODES:
        scene = make_pack(source, mode, shot)["project"]["scenes"][0]
        actors = []
        finishes = []
        for actor in scene["actors"]:
            name = actor["name"]
            if name in ("Silk", "Brush", "Nacre") and mode != "pbr":
                finish, = actor["components"].pop()["material"]["finishes"]
                assert finish["slot"] == name
                assert abs(finish.pop("lighting") - (0 if mode == "view" else .78)) < 1e-5
                finishes.append(finish)
            actions = [[x["kind"] for x in s["instructions"]] for s in actor["strands"]]
            actors.append((name, actor["components"], actions))
        settings.append((scene["world"], actors))
        if finishes:
            palettes.append(finishes)
    assert all(case == settings[0] for case in settings), shot
    assert len(palettes) == 3 and all(p == palettes[0] for p in palettes), shot


def xdo(*args):
    return sp.run(["xdotool", *args], capture_output=True).stdout.split()


def record(player, source, out, shot, mode):
    base = out / f"{shot}-{mode}"
    file = base.with_suffix(".pack")
    file.write_text(json.dumps(make_pack(source, mode, shot)))
    env = dict(os.environ, BLOCKLOOM_TRACE_FINISH="1")
    for key in ("PLAIN_MATERIALS", "COMPARE_COSINE", "PROFILE_SECONDS"):
        env.pop("BLOCKLOOM_"+key, None)
    if mode == "cosine":
        env["BLOCKLOOM_COMPARE_COSINE"] = "1"
    if shot == "pointer":
        env["BLOCKLOOM_PLAIN_MATERIALS"] = "1"
    log = base.with_suffix(".log")
    with log.open("wb") as f:
        p = sp.Popen([player, "--play", file], stdout=f, stderr=f, env=env)
        try:
            deadline = time.monotonic()+40
            while time.monotonic() < deadline:
                assert p.poll() is None, log
                wins = xdo("search", "--onlyvisible", "--pid", str(p.pid))
                if wins:
                    break
                time.sleep(.1)
            win = wins[0]
            xdo("windowsize", win, "960", "540")
            xdo("windowfocus", win)
            time.sleep(4)
            frames = []
            for i, k in enumerate("asdsa" if shot == "pointer" else KEYS):
                if i == 0:
                    # Reapply the first absolute pose after startup and pipeline creation.
                    xdo("key", "--delay", "100", k)
                    time.sleep(.6)
                xdo("keydown", k)
                time.sleep(.08)
                xdo("keyup", k)
                time.sleep(.17)
                im = ImageGrab.grab((0, 0, 960, 540), xdisplay=os.environ["DISPLAY"])
                assert p.poll() is None and np.asarray(im).std() > 4, log
                if shot == "pointer":
                    im = im.convert("L").convert("RGB")
                if i in (0, 15, 31) or shot == "pointer":
                    im.save(out / f"{base.name}-{i}.png")
                frames.append(np.asarray(im))
            assert all(not np.array_equal(a, b) for a, b in zip(frames, frames[1:])), log
            text = log.read_text()
            assert "ERROR" not in text and "panicked" not in text, log
            if shot in ("pointer", "reflection") or mode in ("pbr", "dark"):
                assert "Finish pipeline" not in text, log
                if shot == "reflection" and mode not in ("pbr", "repeat"):
                    assert "Using base PBR" in text, log
            else:
                assert all(f'Finish slot "{s}"' in text for s in ("Nacre", "Brush", "Silk")), log
                assert ("LOOM_COSINE" in text) == (mode == "cosine"), log
            return np.stack(frames)
        finally:
            if p.poll() is None:
                p.terminate()
            p.wait(timeout=20)


def assemble(out):
    from PIL import Image, ImageDraw, ImageFont
    font = ImageFont.truetype("DejaVuSans.ttf", 22)
    labels = ("Ordinary PBR", "View ramp", "Lit finish", "Cosine trial")
    titles = ("Moving key and camera", "Grazing plate", "Single light and moving shutter",
              "Distant detail", "SSR, base PBR fallback")
    command = [
        "ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
        "-video_size", "1920x1160", "-framerate", "12", "-i", "-", "-an", "-c:v", "libx264",
        "-threads", "3", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-crf", "13",
        str(out/"comparison.mp4")]
    metrics = {}
    with sp.Popen(command, stdin=sp.PIPE) as video:
        for shot, title in zip(SHOTS, titles):
            frames = [np.load(out/f"{shot}-{mode}.npy", mmap_mode="r") for mode in MODES]
            def diff(a, b):
                return float(np.abs(a.astype(np.int16)-b).mean())
            metrics[shot] = {m: dict(
                vs_pbr=diff(f, frames[0]), vs_lit=diff(f, frames[2]),
                temporal_mae=diff(f[1:], f[:-1]),
                repeated=[i for i in range(1, len(f)) if np.array_equal(f[i], f[i-1])])
                for m, f in zip(MODES, frames)}
            if shot == "reflection":
                repeat = np.load(out/"reflection-repeat.npy", mmap_mode="r")
                metrics[shot]["pbr_repeat_mae"] = diff(frames[0], repeat)
            else:
                # Pixel changes are display values, including AA and tone mapping.
                pbr = frames[0].astype(np.int16)
                if shot == "shadow":
                    dark = np.load(out/"shadow-dark.npy", mmap_mode="r")
                    unchanged = np.all(pbr == dark, axis=3)
                    metrics[shot]["no_direct_delta_pixels"] = int(unchanged.sum())
                for mode, f in zip(MODES[1:], frames[1:]):
                    delta = f.astype(np.int16)-pbr
                    row = metrics[shot][mode]
                    row["signed_change_mae_vs_pbr"] = float(np.abs(np.diff(delta, axis=0)).mean())
                    row["positive_luma_peak"] = float((delta @ np.array([.2126, .7152, .0722])).max())
                    if shot == "shadow":
                        row["delta_peak_where_pbr_equals_dark"] = int(np.abs(delta[unchanged]).max())
            for i in [*range(len(KEYS)), *range(len(KEYS)-2, 0, -1)]:
                page = Image.new("RGB", (1920, 1160), "#121922")
                draw = ImageDraw.Draw(page)
                for j, (label, f) in enumerate(zip(labels, frames)):
                    x, y = 960*(j%2), 580*(j//2)
                    page.paste(Image.fromarray(f[i]), (x, y+40))
                    draw.text((x+16,y+6), label, font=font, fill="white")
                    draw.text((x+940,y+6), title, font=font, fill="#adbfcd", anchor="ra")
                if i == 15:
                    page.save(out/f"{shot}.png")
                video.stdin.write(page.tobytes())
        page = Image.new("RGB", (1920, 1160), "#121922")
        draw = ImageDraw.Draw(page)
        for k, f in zip("ASDSA", np.load(out/"pointer-plain.npy")):
            page.paste(Image.fromarray(f).resize((1920,1080)), (0,80))
            draw.rectangle((0,0,1920,80),fill="#121922")
            draw.text((35,25), f"Finish disabled, grayscale     Key {k}", font=font, fill="white")
            for _ in range(10):
                video.stdin.write(page.tobytes())
    assert video.returncode == 0
    (out/"metrics.json").write_text(json.dumps(metrics, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for key in ("player", "source", "out"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--shots", nargs="+", default=SHOTS, choices=SHOTS)
    parser.add_argument("--continue-capture", action="store_true",
                        help="Keep complete arrays from the same player, gallery and display")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    shutil.copytree(args.source/"assets", args.out/"assets", dirs_exist_ok=True)
    for shot in args.shots:
        if shot != "pointer":
            check_match(args.source, shot)
        modes = {"pointer": ("plain",), "reflection": (*MODES, "repeat"),
                 "shadow": (*MODES, "dark")}.get(shot, MODES)
        for mode in modes:
            target = args.out/f"{shot}-{mode}.npy"
            if args.continue_capture and target.exists():
                continue
            print(shot, mode, flush=True)
            frames = record(args.player.resolve(), args.source, args.out.resolve(), shot, mode)
            pending = target.with_suffix(".part.npy")
            np.save(pending, frames)
            pending.replace(target)
    if set(args.shots) == set(SHOTS):
        assemble(args.out)

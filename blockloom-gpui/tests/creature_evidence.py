"""Private display recording and checks shared by creature Studio and player runs."""
import dbus
import json
import time
from contextlib import contextmanager
import hashlib
import io
import os
from pathlib import Path
import shutil
import signal
import subprocess as sp

import numpy as np
from PIL import ImageGrab
from room_layout import PROPS, accessible, xdo


def snapshot(source, dest):
    # A separate private project must not inherit another Studio process's lock or session.
    def skip(folder, _):
        return [".blockloom"] if Path(folder) == source else []
    shutil.copytree(source, dest, ignore=skip)


def binary(exe):
    with Path(exe).open("rb") as stream:
        return {"path": str(exe), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}


@contextmanager
def movie(path, window):
    rect = dict(line.split("=", 1) for line in
                xdo("getwindowgeometry", "--shell", window).splitlines())
    size = "x".join(str(int(rect[k]) // 2 * 2) for k in ("WIDTH", "HEIGHT"))
    origin = f"{os.environ['DISPLAY']}+{rect['X']},{rect['Y']}"
    process = sp.Popen([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
        "-f", "x11grab", "-framerate", "20", "-video_size", size, "-i", origin,
        "-an", "-c:v", "libx264", "-threads", "2", "-pix_fmt", "yuv420p",
        "-preset", "veryfast", "-crf", "19", "-movflags", "+faststart", path])
    try:
        yield
    finally:
        if process.poll() is None:
            process.send_signal(signal.SIGINT)
        if process.wait(timeout=15) not in (0, 255):
            raise RuntimeError("Capture failed")


def frame(out, name, expected, studio=False):
    image = ImageGrab.grab(xdisplay=os.environ["DISPLAY"])
    image.save(out / f"{name}.png")
    box = (312, 233, 882, 286) if studio else (6, 4, 716, 60)
    hud = image.crop(box)
    data = io.BytesIO()
    hud.resize((hud.width * 2, hud.height * 2)).save(data, format="PNG")
    status = sp.check_output(["tesseract", "stdin", "stdout", "--psm", "7"],
                             input=data.getvalue(), stderr=sp.DEVNULL).decode().strip()
    print(name, status, flush=True)
    assert expected.lower() in status.lower(), (name, status)
    # The first bright ochre row in the central strip is the top of the seed.
    line = image.crop((572, 299, 636, 654) if studio else (445, 65, 515, 580))
    r, g, b = np.array(line.convert("RGB")).transpose(2, 0, 1)
    rows = np.flatnonzero(((r > 186) & (g > 160) & (b < 150)).sum(axis=1) > 16)
    return int(rows[0]) if rows.size else None


def studio(app,bus):
    def wait(test, why, seconds=22):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            assert app.poll() is None, "Studio exited"
            value = test()
            if value:
                return value
            time.sleep(.12)
        raise TimeoutError(why)

    windows = wait(lambda: xdo("search", "--onlyvisible", "--pid", app.pid, check=False),
                   "Waiting for Blockloom", 60)
    window = windows.splitlines()[0]
    xdo("windowfocus", "--sync", window)
    status = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    status.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(True), dbus_interface=PROPS)

    def see(name):
        wait(lambda: any(name in n["name"] for n in accessible(bus)), name)

    def click(name):
        def find():
            return next((n["bounds"] for n in reversed(accessible(bus, name))
                         if n.get("bounds") and n["name"] == name
                         and (name not in ("Undo", "Redo") or n["bounds"][1] > 50)), None)
        x, y, w, h = wait(find, name)
        print(f"Click {name} at {x} {y} {w} {h}", flush=True)
        xdo("mousemove", "--window", window, x + w//2, y + h//2, "click", "1")
        time.sleep(.18)

    def edit(name, value):
        click(name)
        xdo("key", "--clearmodifiers", "ctrl+a")
        xdo("type", "--delay", 40, value)
        time.sleep(.2)

    return window, wait, see, click, edit


def running(app, out, exe):
    def runtime_processes():
        found=[]
        for children in Path(f"/proc/{app.pid}/task").glob("*/children"):
            try:
                for child in children.read_text().split():
                    path=Path(f"/proc/{child}/exe").readlink()
                    if "blockloom-runtime" in str(path):
                        found.append(str(path))
            except OSError:
                continue
        return found
    binaries = {"studio": binary(Path(f"/proc/{app.pid}/exe").readlink()),
                "play": [binary(path) for path in runtime_processes()]}
    assert len(binaries["play"]) == 1 and binaries["play"][0]["path"] == str(exe.with_name("blockloom-runtime"))
    (out / "binaries.json").write_text(json.dumps(binaries, indent=2))

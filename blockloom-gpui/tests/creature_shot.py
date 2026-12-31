#!/usr/bin/env python3
"""Render one supplied pack with the branch player on an authenticated private display."""
import argparse
import json
import os
from pathlib import Path
import time
from PIL import ImageGrab
from creature_evidence import binary, movie
from room_layout import launch, session, xdo


def run(app, bus, out, player, scale, reopen):
    deadline = time.monotonic() + 50
    while time.monotonic() < deadline:
        assert app.poll() is None, "Player closed"
        windows = xdo("search", "--onlyvisible", "--pid", app.pid, check=False)
        if windows:
            break
        time.sleep(.06)
    else:
        raise TimeoutError("No player window")
    window = windows.splitlines()[0]
    xdo("windowfocus", "--sync", window)
    xdo("mousemove", "1260", "860")
    rect = dict(line.split("=", 1) for line in
                xdo("getwindowgeometry", "--shell", window).splitlines())
    x, y, w, h = [int(rect[key]) for key in ("X", "Y", "WIDTH", "HEIGHT")]
    assert (w, h) == (960, 720), (w, h)

    def still(name="image"):
        assert app.poll() is None, "Player closed"
        image = ImageGrab.grab(xdisplay=os.environ["DISPLAY"], bbox=(x, y, x+w, y+h))
        image.save(out / f"{name}.png")

    path = Path(f"/proc/{app.pid}/exe").readlink()
    assert path == (exe if config["pack"] else exe.parent / ".blockloom-player")
    if config["mode"] == "refit":
        time.sleep(3.3)
        with movie(out / "capture.mp4", window):
            time.sleep(1.0)
            still("attached")
            xdo("key", "e")
            time.sleep(1.2)
            still("fallen")
            time.sleep(config["seconds"])
            still("returned")
    elif config["mode"] == "movie":
        with movie(out / "capture.mp4", window):
            time.sleep(config["seconds"])
            still()
    elif config["mode"] == "timing":
        assert app.wait(timeout=config["seconds"] + 40) == 0
        stats = json.loads((out / "profile.json").read_text())
        assert stats["frames"] > 0 and stats["seconds"] >= config["seconds"]
    else:
        time.sleep(config["seconds"])
        still()
    (out / "binary.json").write_text(json.dumps(binary(path), indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--private", type=int)
    parser.add_argument("--pack", type=Path)
    parser.add_argument("--seconds", type=float, default=4)
    parser.add_argument("--mode", choices=["movie", "timing", "still", "refit"], default="still")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(exist_ok=True, parents=True)
    exe = args.binary.resolve()
    request = out / "shot.json"
    if args.private:
        os.environ["GIO_USE_VFS"] = "local"
        config = json.loads(request.read_bytes())
        if config["mode"] == "timing":
            os.environ.update(BLOCKLOOM_PROFILE_SECONDS=str(config["seconds"]),
                              BLOCKLOOM_PROFILE_WARMUP="1", BLOCKLOOM_PROFILE_MEMORY="1",
                              BLOCKLOOM_PROFILE_OUT=str(out / "profile.json"),
                              BLOCKLOOM_PROFILE_PASSES="0")
        argv = ["--play", config["pack"]] if config["pack"] else []
        session(args.private, exe, out, False, 1, run, argv)
    else:
        request.write_text(json.dumps({"pack": str(args.pack.resolve(strict=True)) if args.pack else None,
                                      "mode": args.mode, "seconds": args.seconds}))
        launch(exe, out, False, 1, __file__)

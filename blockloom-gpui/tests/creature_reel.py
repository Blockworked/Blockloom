#!/usr/bin/env python3
"""Lay out real player frames side by side, trimming blank startup on each stream."""
import argparse
from pathlib import Path
import subprocess as sp

import numpy as np

FONT = Path(__file__).resolve().parents[2] / "res/fonts/AtkinsonHyperlegibleNext-Medium.ttf"


def caption(text):
    return (f"pad=iw:ih+44:0:44:color=0x142334,drawtext=fontfile='{FONT}':fontsize=21:"
            f"fontcolor=0xfff9e8:text='{text}':x=22:y=12")


def movie(out, paths, graph):
    command = ["ffmpeg", "-loglevel", "error", "-nostdin", "-filter_complex_threads", "2"]
    for path in paths:
        command.extend(["-threads", "2", "-i", path])
    sp.run(command + ["-filter_complex", graph, "-map", "[out]", "-an", "-r", "20",
                      "-c:v", "libx264", "-preset", "medium", "-threads", "2",
                      "-crf", "19", "-pix_fmt", "yuv420p", "-movflags", "+faststart", out],
           check=True)


def studio(root, out):
    movie(out, [root / "create-play.mp4", root / "revise.mp4"],
          "[0:v]split[make][preview];"
          "[make]trim=end=23,setpts=(PTS-STARTPTS)/2," + caption("Build Bellroot in Studio   2x") + "[a];"
          "[preview]trim=start=23,setpts=PTS-STARTPTS," +
          caption("Move the seed, block the route and lower the platform   1x") + "[b];"
          "[1:v]setpts=PTS-STARTPTS," + caption("Reopen, vary one part, undo and save   1x") +
          "[c];[a][b][c]concat=n=3:v=1:a=0[out]")


def surface(root, out):
    title = "Edit the call and action" if (root / "action.png").exists() else "Surface editing and review"
    movie(out, [root / "edit.mp4", root / "play.mp4"],
          "[0:v]setpts=(PTS-STARTPTS)/1.6," + caption(f"{title}   1.6x") + "[a];"
          "[1:v]setpts=PTS-STARTPTS," + caption("Play after reopening   1x") +
          "[b];[a][b]concat=n=2:v=1:a=0[out]")


def start(movie):
    command = ["ffmpeg", "-loglevel", "error", "-threads", "2", "-i", movie, "-vf",
               "scale=96:72", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"]
    data = sp.check_output(command)
    frames = np.frombuffer(data, dtype=np.uint8).reshape(-1, 72, 96, 3)
    ready = np.std(frames[:, 13:56, 12:86], axis=(1, 2)).max(axis=1) > 12
    first = int(np.flatnonzero(ready[:-1] & ready[1:])[0])
    print(movie, first, "frames of startup", flush=True)
    return first


def pair(root, out, view, names, width=720):
    paths = [root / v / "capture.mp4" for v in view]
    graph = ""
    for i, (path, label) in enumerate(zip(paths, names)):
        graph += (f"[{i}:v]trim=start_frame={start(path)},setpts=PTS-STARTPTS,"
                  f"scale={width}:-2:flags=lanczos," + caption(label) + f"[v{i}];")
    inputs = "".join(f"[v{i}]" for i in range(len(view)))
    movie(out, paths, graph + inputs + f"hstack=inputs={len(view)}:shortest=1[out]")


def walk(root, out):
    clip = root / "capture.mp4"
    graph = f"[0:v]trim=start_frame={start(clip)},setpts=PTS-STARTPTS,"
    movie(out, [clip], graph + caption("Tide pools   Seed 2   Crawler and wader") + "[out]")


def turntable(root, out):
    pair(root, out, ["keywing-smooth/orbit", "keywing-grid/orbit", "crawler/orbit"],
         ["Smooth", "Cubic", "Crawler"], 600)


def distance(root, out):
    pair(root, out, ["keywing-smooth/lod", "keywing-grid/lod", "crawler/lod"],
         ["Smooth   Camera retreat", "Cubic   Camera retreat", "Crawler   Camera retreat"], 560)


def stills(out, views, width=720):
    cmd = ["ffmpeg", "-v", "error", "-nostdin", "-filter_complex_threads", "2"]
    graph = ""
    for i, (path, text) in enumerate(views):
        cmd.extend(["-i", path / "image.png"])
        graph += f"[{i}:v]scale={width}:-2:flags=lanczos," + caption(text) + f"[p{i}];"
    graph += "".join(f"[p{i}]" for i in range(len(views))) + f"hstack=inputs={len(views)}[out]"
    sp.run(cmd + ["-filter_complex", graph, "-map", "[out]", "-frames:v", "1", "-q:v", "2", out],
           check=True)


FORMS = {"keywing-smooth": "Smooth", "keywing-grid": "Cubic", "keywing-paper": "Paper",
         "crawler": "Crawler"}


def sheets(root, out):
    out.mkdir(exist_ok=True, parents=True)
    for folder, name in FORMS.items():
        path = root / folder
        stills(out / f"{folder}.jpg", [(path / "still-control", f"{name}   Original"),
                                       (path / "still", f"{name}   Layered")])
        stills(out / f"{folder}-draws.jpg", [(path / f"still-{n}", f"Seed {n}") for n in [1, 5, 25]], 560)
        if folder != "crawler":
            title = "call" if folder == "keywing-smooth" else f"{folder}-call"
            stills(out / f"{title}.jpg", [(path / "still", "At rest"),
                                         (path / "signal", "During the call")])
    path = root / "keywing-smooth"
    stills(out / "close.jpg", [(path / "portrait", "Hinged bill and primaries"),
                               (root / "crawler/portrait", "Plates and membranes")], 960)
    stills(out / "close-profiles.jpg", [(root / "keywing-grid/portrait", "Cubic profile"),
                                        (root / "keywing-paper/portrait", "Paper profile")], 960)
    stills(out / "ink.jpg", [(path / "ink", "Keywing"), (root / "keywing-grid/ink", "Cubic"),
                             (root / "keywing-paper/ink", "Paper")], 560)


def gallery(root, out):
    sheets(root, out)
    for folder, name in FORMS.items():
        path = root / folder
        pair(path, out / f"{folder}.mp4", ["play-control", "play"],
             [f"{name}   Original", f"{name}   Layered"])
        pair(path, out / f"{folder}-distance.mp4", ["play", "far"],
             [f"{name}   Game camera", f"{name}   Distant camera"])
    turntable(root, out / "turntable.mp4")
    distance(root, out / "retreat.mp4")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    tools = {"studio": studio, "surface": surface, "gallery": gallery, "walk": walk,
             "distance": distance, "sheets": sheets, "turntable": turntable}
    p.add_argument("mode", choices=list(tools))
    p.add_argument("root", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    tools[args.mode](args.root, args.output)

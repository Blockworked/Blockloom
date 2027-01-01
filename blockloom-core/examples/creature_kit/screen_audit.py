#!/usr/bin/env python3
"""Measure rendered motion in private player recordings. No human or gameplay verdict."""
import argparse
import csv
from hashlib import sha256
import json
from pathlib import Path
import subprocess as sp

import numpy as np
from PIL import Image


def frames(movie):
    cmd = ["ffmpeg", "-loglevel", "error", "-threads", "2", "-i", movie,
           "-pix_fmt", "rgb24", "-f", "rawvideo", "-"]
    with sp.Popen(cmd, stdout=sp.PIPE) as process:
        while data := process.stdout.read(960 * 720 * 3):
            yield np.frombuffer(data, dtype=np.uint8).reshape(720, 960, 3)
        assert process.wait() == 0


def flight(frame):
    # The caption follows the call event. Measure the independent scarlet outline above the HUD.
    letters = np.nonzero(frame[670:703, 24:480, 0] > 153)[1]
    text = int(max(letters, default=0))
    r, g, b = frame[120:580].transpose(2, 0, 1).astype(np.int16)
    scarlet = (r > 103) & (r > g+40) & (r > b+36) & (g < b+22)
    y, x = np.nonzero(scarlet)
    if len(y) < 65:
        return
    # Isolate the row band containing the body. The rock canopy has red-tipped reeds.
    bands = np.split(y, np.flatnonzero(np.diff(y)>3)+1)
    body = max(bands,key=len)
    keep = (y >= body[0]) & (y <= body[-1])
    x, y = x[keep], y[keep]
    top, mid = np.percentile(y, [.18, 50])
    left, centre, right = np.percentile(x, [2.5, 50, 98.5])
    span = right-left
    if span < 30:
        return
    # Reject the amber bill and the pale throat. The wing is left of the median scarlet pixel.
    cream = (r > 178) & (g > 153) & (b > 111) & (r > b+14) & (b+94 > r) & (g > b+9)
    region = cream[max(0, int(mid-span*.3)):int(mid+span*.3),
                   max(0, int(left-span*.15)):int(centre)]
    return text, span, mid-top, region.sum()


def calls(folder, view):
    movie = folder / view / "capture.mp4"
    values = [flight(f) for f in frames(movie)]
    line = np.array([x or [0]*4 for x in values])
    text, width, height, mark = line.T
    # At 960x720 the calling string ends at column 139, between the short and long labels.
    cue = np.where((text >= 125) & (text < 154))[0]
    if len(cue) < 4 or np.any(np.diff(cue) != 1):
        raise ValueError(f"Check the call in {movie}: {cue}")
    i, j = cue[0], cue[-1]
    before = slice(i-15, i-4)
    after = slice(j+4, j+13)
    active = cue[1:-1]
    flight_time = slice(i-20, j+19)
    reference = max(np.median(height[before]), np.median(height[after]))
    peak = np.median(height[active])
    wing = mark[flight_time]
    if not (np.median(text[before]) > 220 and np.median(text[after]) < 110 and
            np.min(width[flight_time]) > 0 and np.min(wing) > 5 and peak > reference*1.12):
        raise ValueError(f"Inspect the crest and mark in {movie}: {reference} {peak} {wing.min()}")
    return dict(form=folder.name, view=view, start=i, end=j, active=len(cue),
                crest_idle=round(reference, 2), crest_raised=round(peak, 2),
                min_cream=int(wing.min()), median_cream=int(np.median(wing)),
                sampled=len(wing), span=int(np.median(width[flight_time])))


def retreat(folder):
    rows = []
    for frame in frames(folder / "lod/capture.mp4"):
        field = frame[36:684, 12:948].astype(np.int16)
        delta = np.abs(field - field[0,0]).max(axis=2)
        item = delta > 22
        y,x = np.nonzero(item)
        span = int(np.ptp(x)+1) if len(x) else 0
        r,g,b = field.transpose(2,0,1)
        cream = item & (r > 182) & (g > 165) & (b > 116) & (b < r-8)
        rows.append([span, item.sum(), cream.sum()])
    samples = np.asarray(rows)
    wide = np.where(samples[:,0] >= samples[:,0].max() * .95)[0]
    assert len(wide) >= 6 and wide[-1]-wide[0] > 100
    valid = samples[wide[0]:wide[-1]+1]
    # Camera holds at 11 m past its start twice. Use interior spans, excluding the ramps.
    relative = .18 if folder.name == "crawler" else .33
    width = valid[:,0].max()
    matches = np.flatnonzero(abs(valid[:,0] / width - relative) < .033)
    runs = np.split(matches, np.where(np.diff(matches) > 1)[0]+1)
    # Exclude the ramp at both ends. Measure six consecutive frames near each centre.
    holds = [r[len(r)//2-3:len(r)//2+3] for r in runs if len(r) >= 8]
    if len(holds) < 2:
        raise ValueError(f"Inspect camera plateaus in {folder}: {matches}")
    plateaus = [valid[idx] for idx in holds]
    def variation(q):
        return round(max(np.ptp(p[:,q])/max(1,np.median(p[:,q])) for p in plateaus), 4)
    np.savetxt(folder/"retreat.csv", samples, fmt="%d", delimiter=",",
               header="span,pixels,cream", comments="")
    return dict(form=folder.name, near_width=int(width), min_width=int(valid[:,0].min()),
                lost_frames=int((valid[:,0]==0).sum()), min_ink=int(valid[:,2].min()),
                hold_frames=sum(map(len, holds)), hold_width=int(np.median(plateaus[0][:,0])),
                area_range=variation(1), cream_range=variation(2),
                return_ratio=round(float(valid[-1,1]/valid[0,1]), 3))


def report(dest, rows):
    print(*rows, sep="\n")
    with dest.open("w",newline="") as f:
        writer=csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def still_pairs(root, repeat):
    """Compare independently built views, including all pixels in the captured window."""
    def views(folder):
        return {f.relative_to(folder) for f in folder.glob("*/*/image.png")
                if not (f.parent/"capture.mp4").exists()}

    paths = views(root)
    if not paths or paths != views(repeat):
        raise ValueError("Different static views: capture the same profiles and seeds twice")
    rows = []
    for rel in sorted(paths):
        def read(folder):
            path = folder/rel
            meta = json.loads((path.parent/"build.json").read_bytes())
            with Image.open(path) as picture:
                data = np.array(picture.convert("RGB"), dtype=np.int16)
            return meta, data

        a, before = read(root)
        b, after = read(repeat)
        if before.shape != after.shape or any(a.get(k) != b.get(k)
                                              for k in ["form", "view", "sample", "metrics"]):
            raise ValueError(f"Different views at {rel}: check camera, sample and asset metrics")
        error = np.max(np.abs(before - after), axis=2)
        rows.append(dict(form=a["form"], view=a["view"], sample=a["sample"],
                         pixels=error.size, changed=int(np.count_nonzero(error)),
                         peak=int(error.max()), before=sha256(before.astype("u1")).hexdigest(),
                         after=sha256(after.astype("u1")).hexdigest()))
    return rows


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("--compare-stills", type=Path)
    opts = p.parse_args()
    if opts.compare_stills:
        report(opts.root/"stills.csv", still_pairs(opts.root, opts.compare_stills))
        raise SystemExit(0)
    forms = ["keywing-smooth", "keywing-grid", "keywing-paper"]
    report(opts.root/"calls.csv", [calls(opts.root/form, cam) for form in forms for cam in ("play","far")])
    report(opts.root/"distance.csv", [retreat(opts.root/form) for form in [*forms[:2], "crawler"]])

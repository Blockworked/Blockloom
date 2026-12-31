#!/usr/bin/env python3
"""Check a lossless 960 x 720 recording of a Sections offset or tilt sweep."""

import argparse
import math
import subprocess
from collections import Counter
from pathlib import Path

import numpy as np


def frames(path):
    command = [
        "ffmpeg",
        "-loglevel",
        "error",
        "-threads",
        "3",
        "-i",
        str(path),
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]
    with subprocess.Popen(command, stdout=subprocess.PIPE) as p:
        while data := p.stdout.read(960 * 720 * 3):
            yield np.frombuffer(data, dtype=np.uint8).reshape((720, 960, 3))
        if p.wait() != 0:
            raise RuntimeError("Video decode failed: record the complete sweep as FFV1")


# Reconstruct pixel-center rays from the authored pinhole camera, in cm.
EYE = np.array([0, 162, 730])
FORWARD = -EYE / np.linalg.norm(EYE)
UP = np.cross([1, 0, 0], FORWARD)


def direction(x, y):
    f = 360 / math.tan(math.radians(75 / 2))
    return FORWARD + ((360 - y) / f)[..., None] * UP + ((x - 480) / f)[..., None] * [1, 0, 0]


def rays(x1, x2):
    y, x = np.mgrid[230:455, x1:x2]
    return direction(x + 0.5, y + 0.5)


def sphere():
    d = rays(198, 385)
    c = EYE - [-280, 0, 0]
    distance = c @ c - ((d @ c) ** 2 / np.sum(d * d, axis=2))
    return lambda w: distance < 103**2 - w * w


def orientation(tilt):
    # Independently intersect each lifted ray with eight source half-spaces.
    basis = np.eye(4)
    for i, j, degrees in [(0, 3, 37), (1, 2, -12), (1, 3, 33), (0, 2, -22), (2, 3, 27), (0, 1, 10)]:
        angle = math.radians(degrees)
        c, s = math.cos(angle), math.sin(angle)
        basis[[i, j]] = np.array([[c, -s], [s, c]]) @ basis[[i, j]]
    # Rotate the world back into the lab camera's frame.
    c, s = math.cos(tilt), math.sin(tilt)
    basis[[1, 3]] = np.array([[c, s], [-s, c]]) @ basis[[1, 3]]
    return basis


def tesseract(samples, tilt=0):
    basis = orientation(tilt)
    dirs = samples @ basis[:3]
    intercept = -EYE @ basis[:3] / dirs
    slope = -basis[3] / dirs
    depth = 76 / np.abs(dirs)

    def visible(w):
        center = intercept + slope * w
        return (center - depth).max(axis=-1) < (center + depth).min(axis=-1)

    return visible


def chart_contrast(frame, samples, w, tilt):
    # Recover the front side and local point from the authored half spaces.
    # Compare the dark leading seams in weave.png with the same face interiors.
    basis = orientation(tilt)
    d = samples @ basis[:3]
    p = EYE @ basis[:3] + w * basis[3]
    entry = -p / d - 76 / np.abs(d)
    t = entry.max(axis=-1)
    q = p + d * t[..., None]
    face = entry.argmax(axis=-1)
    valid = (np.abs(q) <= 72).sum(axis=-1) == 3
    valid &= np.abs(q).max(axis=-1) < 76.00001
    u, v = q[..., 0], q[..., 1]
    x, y, z = u, v, q[..., 2]
    u = np.where(face == 0, z, u)
    v = np.where((face == 1) | (face == 3), z, v)
    u = np.where(
        ((face == 0) & (x > 0)) | ((face == 2) & (z < 0)) | ((face == 3) & (q[..., 3] > 0)), -u, u
    )
    v = np.where((face == 1) & (y > 0), -v, v)
    value = frame[230:455, 385:582, :2].mean(axis=2)

    def scores(shift):
        a = (0.5 + u / 55 + shift) % 1
        b = (0.5 - v / 55 + shift) % 1
        line = valid & (np.minimum(a, b) < 2 / 64)
        inside = valid & (np.minimum(a, b) > 0.25) & (np.maximum(a, b) < 0.9)
        total, count = 0.0, 0
        for i in range(4):
            dark = value[line & (face == i)]
            plain = value[inside & (face == i)]
            if len(dark) >= 8 and len(plain) >= 30:
                total += (plain.mean() - dark.mean()) * len(dark)
                count += len(dark)
        return total, count

    return [scores(0), scores(0.25)]


def masks(im):
    r, g, b = im[230:455, 198:785].astype(np.int16).transpose((2, 0, 1))
    orb = (g > r + 24) & (g > b - 7) & (g > 62) & (b > r + 16)
    gold = (r > b + 20) & (g > b + 7) & (r > 55)
    violet = (b > r + 24) & (r > g + 7) & (b > 80)
    coral = (r > b + 42) & (g < b + 33) & (r > 115)
    return orb[:, :187], gold[:, 187:384], violet[:, 384:], coral[:, 384:]


def mismatch(predicted, displayed, box_offset=None, tilt=0):
    # Allow one pixel at a silhouette for coverage and sphere tessellation.
    inside, outside = predicted.copy(), predicted.copy()
    for i in [-1, 0, 1]:
        for j in [-1, 0, 1]:
            neighbor = np.roll(predicted, (i, j), (0, 1))
            inside &= neighbor
            outside |= neighbor
    extra = np.count_nonzero(~outside & displayed)
    if box_offset is not None and extra:
        # A thin corner can cover part of a pixel without reaching any
        # neighboring center. Require actual subpixel coverage in that pixel.
        u, v = np.mgrid[0.5:16, 0.5:16] / 16
        for y, x in zip(*np.where(~outside & displayed)):
            if tesseract(direction(385 + x + u, 230 + y + v), tilt)(box_offset).any():
                extra -= 1
    return np.count_nonzero(inside & ~displayed), extra


def offset(im):
    r, g, b = im[106, :, :].T
    cursor = np.where((r > 230) & (g > 130) & (b < 100))[0]
    if len(cursor) not in (4, 5):
        raise RuntimeError("Missing slice ruler: record at native resolution with guides off")
    return round((cursor.mean() - 479.5) / 2)


def degrees(im):
    r, g, b = im[114, :, :].T
    cursor = np.where((r < 110) & (g > 180) & (b > 160))[0]
    if len(cursor) not in (4, 5):
        raise RuntimeError("Missing tilt ruler: record the lab at native resolution")
    return round((cursor.mean() - 479.5) / 5)


def marker(w, tilt):
    # A light-colored post stands in front of the two boxes.
    p = np.array([208.0, (w * math.sin(tilt) - 18) / math.cos(tilt), 110.0]) - EYE
    scale = 360 / math.tan(math.radians(75 / 2)) / (p @ FORWARD)
    return int(360 - scale * (p @ UP)), int(480 + scale * p[0])


def hit(im):
    # The lab's fixed font puts Gap, Coral or Violet at x=279.
    ink = np.where(im[659:687, 275:340, 0].max(axis=0) > 150)[0]
    if not len(ink):
        return "missing"
    return {304: "gap", 322: "coral", 331: "violet"}.get(275 + int(ink[-1]), "unknown")


def check(path, rotating, oblique):
    samples = rays(385, 582)
    globe, cube = sphere(), tesseract(samples)
    last_angle = 0
    seen = set()
    problems = Counter()
    first = {}
    count = 0
    peak = np.zeros(4, dtype=int)
    texture = np.zeros((2, 2))
    sampled = set()
    for count, frame in enumerate(frames(path), 1):
        w = offset(frame)
        angle = degrees(frame)
        tilt = math.radians(angle)
        if rotating and w != 0:
            raise RuntimeError("Offset changed: press A before the tilt recording")
        if not rotating and not oblique and angle:
            raise RuntimeError("Unexpected tilt: press A or use --oblique")
        if oblique and not 5 <= abs(angle) <= 18:
            raise RuntimeError("Unsupported sweep angle: tilt by 5 to 18 degrees")
        if angle != last_angle:
            cube = tesseract(samples, tilt)
            last_angle = angle
        seen.add(angle if rotating else w)
        orb, solid, violet, coral = masks(frame)
        if (angle, w) not in sampled and abs(w) < 85:
            texture += chart_contrast(frame, samples, w, tilt)
            sampled.add((angle, w))
        c, s = math.cos(tilt), math.sin(tilt)
        world_w = w * c
        expected = "violet" if -110 <= world_w <= -34 else "coral" if 34 <= world_w <= 110 else "gap"
        fail = []
        # A tilted slice can cut both boxes away from the probe ray.
        for center, mask in [(-72, violet), (72, coral)]:
            overlap = 75 * abs(s) + 38 * c - abs(w - c * center)
            if (overlap < 0 and mask.sum() > 0) or (overlap >= abs(s) * 3 and mask.sum() < 100):
                fail.append("W pair")
        answer = hit(frame)
        if answer != expected:
            fail.append(f"ray {answer} vs {expected}")
        if frame[marker(w, tilt)].min() < 180:
            fail.append("occlusion")
        delta = (*mismatch(globe(w), orb), *mismatch(cube(w), solid, w, tilt))
        peak = np.maximum(peak, delta)
        for label, pixels in zip(["sphere missing", "sphere extra", "box missing", "box extra"], delta):
            if pixels:
                fail.append(label)
        for label in fail:
            problems[label] += 1
            first.setdefault(label, (count, angle if rotating else w))
    print("Frames", count, "angles" if rotating else "offsets", len(seen), "peak errors", peak.tolist())
    contrast, shifted = texture[:, 0] / np.maximum(texture[:, 1], 1)
    print(
        "Seam samples", int(texture[0, 1]), "contrast", round(contrast, 2), "shifted", round(shifted, 2)
    )
    if texture[0, 1] < 1000 or contrast <= max(3, shifted + 3):
        raise RuntimeError("Missing texture contrast: check texture loading and the local UV chart")
    bound = 55 if rotating else 155
    if not seen or min(seen) > -bound or max(seen) < bound or len(seen) < (50 if rotating else 100):
        raise RuntimeError("Incomplete sweep: capture both ends and the center")
    if problems:
        print("Frames with mismatches", dict(problems), "first frame and value", first)
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("video", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--tilt", action="store_true")
    mode.add_argument("--oblique", action="store_true")
    args = parser.parse_args()
    check(args.video, args.tilt, args.oblique)

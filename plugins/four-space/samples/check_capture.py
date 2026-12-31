#!/usr/bin/env python3
"""Check a lossless 960 x 720 recording of a Sections offset or tilt sweep."""

import argparse
import math
import subprocess
from collections import Counter
from pathlib import Path

import numpy as np


def frames(path, width=960, height=720):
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
        while data := p.stdout.read(width * height * 3):
            yield np.frombuffer(data, dtype=np.uint8).reshape((height, width, 3))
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


def sphere(d=None):
    if d is None:
        d = rays(198, 385)
    c = EYE - [-280, 0, 0]
    distance = c @ c - ((d @ c) ** 2 / np.sum(d * d, axis=2))
    return lambda w: distance < 103**2 - w * w


def pair(d=None):
    # A YW tilt clips the two boxes to different intervals on the Y axis.
    # The blue post and white light cover the front of either section.
    dx, dy, dz = (rays(582, 785) if d is None else d).transpose(2, 0, 1)

    def slab(xmin, xmax, zmin, zmax):
        near = np.maximum(xmin / dx, (zmax - EYE[2]) / dz)
        far = np.minimum(xmax / dx, (zmin - EYE[2]) / dz)
        y, end = EYE[1] + dy * near, EYE[1] + dy * far
        return near < far, np.minimum(y, end), np.maximum(y, end)

    box, low, high = slab(205, 355, -75, 75)
    post, bottom, top = slab(202, 214, 98, 110)

    def visible(w, tilt):
        c, s = math.cos(tilt), math.sin(tilt)
        covered = post & (top * c - w * s > -153) & (bottom * c - w * s < -7)
        for center in [-72, 72]:
            lo = (w * s - 75) / c
            hi = (w * s + 75) / c
            if s != 0:
                lo = max(lo, (center - w * c) / s - 38 / abs(s))
                hi = min(hi, (center - w * c) / s + 38 / abs(s))
            elif abs(w - center) > 38:
                hi = lo
            yield box & ~covered & (lo < hi) & (high > lo) & (low < hi)

    return visible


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
    return seams(value, u, v, valid, face)


def globe_contrast(frame, samples, w, tilt):
    # Globe variant. Lift the analytic entry and undo the authored XW turn.
    p = EYE - [-280, 0, 0]
    a = np.sum(samples * samples, axis=2)
    b = samples @ p
    radius2 = 103**2 - w * w
    discriminant = b * b - a * (p @ p - radius2)
    valid = discriminant > a * radius2 / 4
    t = (-b - np.sqrt(np.maximum(0, discriminant))) / a
    x, y, _ = (p + t[..., None] * samples).transpose(2, 0, 1)
    c, s = math.cos(tilt), math.sin(tilt)
    u = math.sqrt(0.75) * x + 0.5 * (y * s + w * c)
    v = y * c - w * s
    # Remove the smooth diffuse gradient before testing the narrow seams.
    light = frame[230:455, 198:385, 1:].mean(axis=2)
    ambient = sum(np.roll(light, d, axis) for d in (-2, 2) for axis in (0, 1)) / 4
    return seams(light - ambient, u, v, valid, (x > 0) + 2 * (y > 0))


def seams(value, u, v, valid, face):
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


def masks(im, woven=False):
    return colors(im[230:455, 198:785], 187, 384, woven)


def colors(crop, first, second, woven):
    r, g, b = crop.astype(np.int16).transpose((2, 0, 1))
    orb = (g > r + 24) & (g > b - 7) & (g > 62) & (b > r + 16)
    if woven:
        # The printed seams are dark teal. The plinth and background are blue.
        orb |= (g > b) & (b > r + 16) & (g > 62)
    gold = (r > b + 20) & (g > b + 7) & (r > 55)
    violet = (b > r + 24) & (r > g + 7) & (b > 80)
    coral = (r > b + 42) & (g < b + 33) & (r > 115)
    return orb[:, :first], gold[:, first:second], violet[:, second:], coral[:, second:]


def contours(predicted):
    # Allow one pixel at a silhouette for coverage and sphere tessellation.
    inside, outside = predicted.copy(), predicted.copy()
    for i in [-1, 0, 1]:
        for j in [-1, 0, 1]:
            neighbor = np.roll(predicted, (i, j), (0, 1))
            inside &= neighbor
            outside |= neighbor
    return inside, outside


def edge_samples(x, y):
    # The Linux lab uses 4x MSAA. A sliver can hit one of these four
    # sample locations without hitting any neighboring pixel center.
    u = np.array([3, 7, 1, 5]) / 8
    v = np.array([1, 3, 5, 7]) / 8
    return direction(x[:, None] + u, y[:, None] + v)


def mismatch(predicted, displayed, coverage=None):
    inside, outside = contours(predicted)
    excess = ~outside & displayed
    extra = np.count_nonzero(excess)
    if coverage is not None and extra:
        y, x = np.where(excess)
        extra -= np.count_nonzero(coverage(x, y + 230).any(axis=1))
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


def check(path, rotating, oblique, woven):
    samples = rays(385, 582)
    orb_samples = rays(198, 385)
    globe, cube, boxes = sphere(), tesseract(samples), pair()
    last_angle = 0
    seen = set()
    problems = Counter()
    first = {}
    count = 0
    peak = np.zeros(8, dtype=int)
    textures = {"Tesseract": np.zeros((2, 2))}
    if woven:
        textures["Globe"] = np.zeros((2, 2))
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
        orb, solid, violet, coral = masks(frame, woven)
        if (angle, w) not in sampled and abs(w) < 85:
            textures["Tesseract"] += chart_contrast(frame, samples, w, tilt)
            if woven:
                textures["Globe"] += globe_contrast(frame, orb_samples, w, tilt)
            sampled.add((angle, w))
        world_w = w * math.cos(tilt)
        expected = "violet" if -110 <= world_w <= -34 else "coral" if 34 <= world_w <= 110 else "gap"
        fail = []
        answer = hit(frame)
        if answer != expected:
            fail.append(f"ray {answer} vs {expected}")
        if frame[marker(w, tilt)].min() < 180:
            fail.append("occlusion")
        purple, red = boxes(w, tilt)

        def cap(x, y):
            return tesseract(edge_samples(385 + x, y), tilt)(w)

        def stack(x, y):
            return tuple(pair(edge_samples(582 + x, y))(w, tilt))

        delta = (
            *mismatch(globe(w), orb),
            *mismatch(cube(w), solid, cap),
            *mismatch(purple, violet, lambda x, y: stack(x, y)[0]),
            *mismatch(red, coral, lambda x, y: stack(x, y)[1]),
        )
        peak = np.maximum(peak, delta)
        labels = [
            f"{part} {error}"
            for part in ("sphere", "box", "violet", "coral")
            for error in ("missing", "extra")
        ]
        for label, pixels in zip(labels, delta):
            if pixels:
                fail.append(label)
        for label in fail:
            problems[label] += 1
            first.setdefault(label, (count, angle if rotating else w))
    print("Frames", count, "angles" if rotating else "offsets", len(seen), "peak errors", peak.tolist())
    for name, texture in textures.items():
        contrast, shifted = texture[:, 0] / np.maximum(texture[:, 1], 1)
        print(
            name,
            "seam samples",
            int(texture[0, 1]),
            "contrast",
            round(contrast, 2),
            "shifted",
            round(shifted, 2),
        )
        if texture[0, 1] < 1000 or contrast <= max(3, shifted + 3):
            raise RuntimeError(
                f"Missing {name} texture contrast: check texture loading and the local UV chart"
            )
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
    parser.add_argument(
        "--woven", action="store_true", help="Check the 30 degree XW textured ball variant"
    )
    args = parser.parse_args()
    check(args.video, args.tilt, args.oblique, args.woven)

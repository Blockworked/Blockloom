#!/usr/bin/env python3
"""Check a stopped Studio slice drag recorded losslessly at 1240 by 920, 30 Hz."""

import argparse
from collections import deque
from pathlib import Path

import numpy as np
from check_capture import colors, contours, direction, frames, pair, sphere, tesseract


def slider(im):
    # Detect the 29 px shift if a pending command collapses the Assets tool.
    y = 781 if im[781, 100, 2] > 205 else 752
    knob = np.where(im[y - 4, 100:500].min(axis=-1) > 165)[0] + 100
    if len(knob) < 7 or len(knob) > 16:
        raise ValueError("Missing slider: show the Four space dock at the bottom")
    center = (knob[0] + knob[-1] + 1) / 2
    return y, round((center - 288) * 790 / 516)


def masks(parts):
    globe, gold, purple, red = parts
    # Exclude the editor focus cross and LightBar selection brackets.
    gold[442 - 365 : 448 - 365, 563 - 519 : 593 - 519] = False
    gold[430 - 365 : 460 - 365, 575 - 519 : 581 - 519] = False
    for side in purple, red:
        side[452 - 365 : 472 - 365, 663 - 641 : 678 - 641] = False
    return np.packbits(np.hstack((globe, gold, purple, red)))


def sections():
    # Free aspect game view, 708 by 446, at (224, 222).
    y, x = np.mgrid[365:507, 402:768]
    d = direction(480 + (x + 0.5 - 578) * 360 / 223, 360 + (y + 0.5 - 445) * 360 / 223)
    ball = sphere(d[:, :117])
    box = tesseract(d[:, 117:239])
    stacks = pair(d[:, 239:])
    for w in range(-160, 161):
        surfaces = ball(w), box(w), *stacks(w, 0)
        yield [masks(group) for group in zip(*(contours(s) for s in surfaces))]


def check(path, cold):
    expected = np.array(list(sections()))
    # The dock updates ahead of the view. Include recent values and pixel rounding.
    recent = deque(maxlen=20)
    moved = 0
    stops = set()
    views = set()
    changes = []
    failures = []
    lag = []
    count = 0
    for count, im in enumerate(frames(path, 1240, 920), 1):
        y, w = slider(im)
        moved += y != 781
        stops.add(w)
        recent.append(w)
        measured = masks(colors(im[365:507, 402:768], 117, 239, False))
        views.add(measured.tobytes())
        candidates = np.clip(np.arange(min(recent) - 2, max(recent) + 3), -160, 160)
        if cold:
            # Discrete jumps. No intermediate pose can explain a missing material.
            candidates = candidates[(abs(candidates) <= 4) | (abs(candidates) == 160)]
            if not len(candidates):
                raise ValueError("Wrong pose: use only the center and empty slices for this check")
            shown = bool(measured.any())
            if not changes or changes[-1] != shown:
                changes.append(shown)
        inside, outside = expected[candidates + 160].transpose(1, 0, 2)
        mismatch = (inside & ~measured) | (~outside & measured)
        if mismatch.any(axis=1).all():
            closest = np.argmin(np.unpackbits(mismatch, axis=1).sum(axis=1))
            failures.append(
                (count, int(candidates[closest]), int(np.unpackbits(mismatch[closest]).sum()))
            )
        else:
            # Lower bound only. A shape can cover the same pixels over many offsets.
            matches = candidates[~mismatch.any(axis=1)]
            newest = np.clip(list(reversed(recent)), -160, 160)
            low = np.minimum.accumulate(newest) - 2
            high = np.maximum.accumulate(newest) + 2
            within = (low[:, None] <= matches) & (matches <= high[:, None])
            lag.append(int(np.argmax(within.any(axis=1))))
    print("Frames", count, "slider values", len(stops), "distinct silhouettes", len(views))
    print("Displaced slider frames", moved, "inconsistent sections", len(failures))
    if lag:
        print("Minimum consistent age in frames, p95 and max", np.percentile(lag, 95), max(lag))
    if cold and changes != [False, True, False, True]:
        raise ValueError("Wrong sequence: open empty, jump to center, then empty and back")
    if (not cold and len(views) < 40) or not stops or min(stops) > -155 or max(stops) < 155:
        raise ValueError("Incomplete drag: cover both ends of the section and the center")
    if failures:
        print("First mismatches (frame, closest W, pixels)", failures[:10])
    if failures or moved:
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("video", type=Path)
    parser.add_argument(
        "--cold", action="store_true", help="Check first appearance after opening empty"
    )
    args = parser.parse_args()
    check(args.video, args.cold)

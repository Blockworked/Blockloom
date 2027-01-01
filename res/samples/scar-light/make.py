#!/usr/bin/env python3
"""Draws the moon of the Scar light sample: its color and its bumps.

    python3 res/samples/scar-light/make.py

The same numbers give the same pictures every time. Needs numpy and Pillow.
"""

import pathlib

import numpy as np
from PIL import Image

HERE = pathlib.Path(__file__).parent
WIDE, HIGH = 1024, 512

rng = np.random.default_rng(554)
lon = (np.arange(WIDE) + 0.5) / WIDE * 2 * np.pi
lat = np.pi / 2 - (np.arange(HIGH) + 0.5) / HIGH * np.pi
lon, lat = np.meshgrid(lon, lat)
point = np.stack([np.cos(lat) * np.cos(lon), np.sin(lat), np.cos(lat) * np.sin(lon)], -1)


def waves(count, low, high):
    """Smooth unevenness with no seam and no pinch at the poles."""
    out = np.zeros((HIGH, WIDE))
    for _ in range(count):
        way = rng.normal(size=3)
        way /= np.linalg.norm(way)
        pitch = np.exp(rng.uniform(np.log(low), np.log(high)))
        out += np.sin(point @ way * pitch + rng.uniform(0, 2 * np.pi)) / pitch**0.9
    return out / np.abs(out).max()


land = waves(60, 2, 9)
rough = waves(160, 14, 70)
seas = 1 / (1 + np.exp(-(land - 0.12) * 12))
height = 0.35 * land + 0.1 * rough
shade = 0.60 - 0.24 * seas + 0.05 * rough

for _ in range(520):
    middle = rng.normal(size=3)
    middle /= np.linalg.norm(middle)
    size = np.radians(0.9 * rng.pareto(1.7) + 0.9)
    if size > np.radians(11):
        continue
    # Worn a little out of round.
    x = np.arccos(np.clip(point @ middle, -1, 1)) / size * (1 + 0.5 * rough)
    deep = size * 2.6
    bowl = np.where(x < 1, x**2 - 1, 0) * 0.8
    rim = 0.45 * np.exp(-(((x - 1) / 0.22) ** 2))
    height += deep * (bowl + rim)
    fresh = rng.random() ** 3
    floor = 1 / (1 + np.exp(np.clip(x + 0.25 * rough - 0.8, -9, 9) * 14))
    shade += 0.16 * fresh * np.exp(-((x / 1.7) ** 2)) - 0.03 * floor

shade = np.clip(shade, 0.16, 0.9)
tint = np.stack([shade * 1.02, shade * 0.99, shade * 0.95], -1)
# Written as the eye sees them: sRGB.
Image.fromarray((np.clip(tint, 0, 1) * 255).astype(np.uint8)).save(HERE / "moon.png", optimize=True)

east = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) / (2 * 2 * np.pi / WIDE)
east /= np.maximum(np.cos(lat), 0.08)
north = np.gradient(height, axis=0) / (-np.pi / HIGH)
normal = np.stack([-east, -north, np.full_like(east, 3.2)], -1)
normal /= np.linalg.norm(normal, axis=-1, keepdims=True)
Image.fromarray(((normal * 0.5 + 0.5) * 255).round().astype(np.uint8)).save(
    HERE / "moon-bumps.png", optimize=True
)

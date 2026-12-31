#!/usr/bin/env python3
"""Stage a presentation of one 515 event using its built-in rest and wander behaviors."""
import argparse
import json
from pathlib import Path
import subprocess


def scene(example, support, folder, yaw, distance):
    subprocess.run([example, support, folder, str(yaw), str(distance)], check=True)
    path = folder / "game.pack"
    data = json.loads(path.read_bytes())
    family, = data["project"]["living"]["creatures"]["families"]
    family["recipe"]["mind"]["moods"] = [
        {"id": "watch", "does": {"do": "rest"}, "speed": 0,
         "until": [{"cue": {"on": "after", "seconds": 14}, "then": "walk"}]},
        {"id": "walk", "does": {"do": "wander", "reach": 2}, "speed": 48,
         "until": [{"cue": {"on": "after", "seconds": 3}, "then": "watch"}]},
    ]
    path.write_text(json.dumps(data))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("view", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--support", type=Path, default=Path(__file__).parent/"marsh-shoe")
    parser.add_argument("--yaw", type=float, default=156)
    parser.add_argument("--distance", type=float, default=2.42)
    args = parser.parse_args()
    scene(args.view, args.support, args.output, args.yaw, args.distance)

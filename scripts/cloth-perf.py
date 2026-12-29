#!/usr/bin/env python3
"""Measure the fixed clock and rendered frames on the same curtain fixtures."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


def run(player, pack, output, args):
    summary = output / f"{pack.stem}.json"
    log = summary.with_suffix(".log")
    with tempfile.TemporaryDirectory(prefix="cloth-profile-") as data:
        env = dict(os.environ, BLOCKLOOM_DATA_DIR=data,
                   BLOCKLOOM_PROFILE_SECONDS=str(args.seconds),
                   BLOCKLOOM_PROFILE_WARMUP=str(args.warmup),
                   BLOCKLOOM_PROFILE_VSYNC="0", BLOCKLOOM_PROFILE_PASSES="1",
                   BLOCKLOOM_PROFILE_OUT=str(summary))
        if args.direct:
            env["BLOCKLOOM_SERVER"] = "direct"
        else:
            env.pop("BLOCKLOOM_SERVER", None)
        with log.open("x") as stream:
            result = subprocess.run([str(player), "--play", str(pack)], env=env,
                                    stdout=stream, stderr=subprocess.STDOUT,
                                    timeout=args.warmup + args.seconds + 120)
    if result.returncode or not summary.is_file() or "ERROR" in log.read_text(errors="replace"):
        raise SystemExit(f"Player failed for {pack.name}: inspect {log}")
    row = json.loads(summary.read_text())
    if not row["frame_ms"] or not row["frames"]:
        raise SystemExit(f"No frame samples: inspect {log}")
    values = [f"{pack.stem:<20}", str(row["frames"])]
    for field in ("frame_ms", "main_ms", "gpu_ms", "fixed_ms"):
        stats = row[field]
        values.append(" ".join(f"{stats[key]:7.3f}" for key in ("p50", "p95", "p99"))
                      if stats else "         unavailable   ")
    print("   ".join(values), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packs", type=Path, help="directory from cloth_lab with --loads")
    parser.add_argument("out", type=Path, help="new directory for player logs and summaries")
    parser.add_argument("--player", type=Path, required=True)
    parser.add_argument("--direct", action="store_true")
    parser.add_argument("--warmup", type=float, default=3)
    parser.add_argument("--seconds", type=float, default=5)
    args = parser.parse_args()
    files = [args.packs / f"curtain-{n}-{mode}.pack" for n in (1, 10, 50)
             for mode in ("empty", "flat", "rigid", "6", "10", "14")]
    if not args.player.is_file() or not all(p.is_file() for p in files):
        parser.error("Missing player or scenes: build the release player and run cloth_lab with --loads")
    if args.out.exists():
        parser.error("Results folder already exists: choose a fresh directory")
    args.out.mkdir(parents=True)
    print("Scene                frames      frame ms                  main ms"
          "                     GPU ms                      fixed ms")
    print("Each series gives p50, p95 and p99")
    for pack in files:
        run(args.player.resolve(), pack.resolve(), args.out.resolve(), args)


if __name__ == "__main__":
    main()

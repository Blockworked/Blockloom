#!/usr/bin/env python3
"""Compare 20 fresh Linux x64 runs of each arena and profile."""

import argparse
import hashlib
import json
import struct
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

FIELDS = ("input", "state", "effects", "state hash", "prefix")
ORACLE = Path(__file__).with_name("check-cohort-trace.py")


def records(path):
    result = []
    with path.open("rb") as stream:
        for tick in range(1, 601):
            for phase in FIELDS:
                length, = struct.unpack("<I", stream.read(4))
                data = stream.read(length)
                if not 0 < length <= 4096 or len(data) != length:
                    raise ValueError(f"{path} tick {tick} invalid {phase} size")
                result.append((tick, phase, data))
        if stream.read(1):
            raise ValueError(f"{path} has more than 600 ticks")
    return result


def check(binary, root, arena, mode):
    control = None
    for repeat in range(20):
        run = root / f"{arena}-{mode}-{repeat}"
        subprocess.run([binary, run, arena, mode, str(repeat)], check=True)
        sample = records(run / "canonical")
        tape = (run / "match.tape").read_bytes()
        if control is None:
            control = sample
            original = tape
            subprocess.run([sys.executable, ORACLE, run / "arena.json", run], check=True)
            rows = [json.loads(line) for line in tape.splitlines()[1:]]
            effects = Counter(e if isinstance(e, str) else next(iter(e))
                              for row in rows for e in row["effects"])
            expected = ("Win", "Collect", "Restart") if arena == "relay" else ("Cross", "Dash")
            if len(rows) != 600 or any(not effects[e] for e in expected):
                raise ValueError(f"{arena}/{mode} insufficient exercise {effects}")
            continue
        for (tick, phase, expected_bytes), (_, _, actual) in zip(control, sample, strict=True):
            if expected_bytes != actual:
                first = next((i for i, (a, b) in enumerate(zip(expected_bytes, actual))
                              if a != b), min(len(expected_bytes), len(actual)))
                raise ValueError(f"{run} tick {tick} first different {phase} byte {first}")
        if tape != original:
            raise ValueError(f"{run} equal fields, different tape or checkpoint")
    print(f"{arena} {mode} 20/20 x 600 ticks, {dict(effects)}, "
          f"canonical SHA256 {hashlib.sha256((run / 'canonical').read_bytes()).hexdigest()}",
          flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="path to the cohort_trace example")
    parser.add_argument("--output", type=Path, help="new directory to keep all compared traces")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        target = args.output or Path(directory) / "runs"
        target.mkdir()
        for arena in ("race", "relay"):
            for mode in ("confirmed", "rollback"):
                check(args.binary.resolve(), target, arena, mode)


if __name__ == "__main__":
    main()

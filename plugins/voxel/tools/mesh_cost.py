#!/usr/bin/env python3
"""Interleave the live cubic mesher with the roadmap and pre-solid sources."""

import argparse
import contextlib
import csv
import io
import json
import math
import os
from pathlib import Path
import random
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCES = ("blockloom-plugin-api", "blockloom-plugin-sdk", "plugins/voxel")
VERSIONS = {"roadmap": "7253a164", "before": "29751795", "current": None}
CASES = ("dense", "land", "stripes", "mix2", "mix25", "seam")
FIELDS = ("ns", "allocations", "requested_bytes", "triangles", "mesh_bytes", "fingerprint")


def stage(root, revision):
    # Only compile the three runtime crates. No editor, GPU or test dependencies.
    root.mkdir(parents=True, exist_ok=True)
    if revision:
        paths = [f"{name}/src" for name in SOURCES]
        archive = subprocess.check_output(
            ["git", "archive", "--format=tar", revision, "--", *paths], cwd=ROOT)
        with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
            tar.extractall(root, filter="data")
    else:
        for name in SOURCES:
            shutil.copytree(ROOT / name / "src", root / name / "src", dirs_exist_ok=True)
    base = (ROOT / "Cargo.toml").read_text()
    shared = "\n".join(line for line in base.splitlines()
                       if line.startswith(("serde =", "serde_json =", "base64 =", "semver =")))
    (root / "Cargo.toml").write_text(f"""[workspace]
members = ["blockloom-plugin-api", "blockloom-plugin-sdk", "plugins/voxel"]
resolver = "3"
[workspace.dependencies]
{shared}
""")
    shutil.copyfile(ROOT / "Cargo.lock", root / "Cargo.lock")
    variant = next(k for k, commit in VERSIONS.items() if revision == commit)
    for name in SOURCES:
        package = Path(name).name
        if package == "voxel":
            package = "blockloom-voxel"
        manifest = f"""[package]
name = "{package}"
version = "0.0.1-{variant}"
edition = "2024"

[features]
testing = []
linked = []
embedded = []
engine = []
definitions = []

[dependencies]
serde.workspace = true
serde_json.workspace = true
base64.workspace = true
semver.workspace = true
"""
        if name == "blockloom-plugin-sdk":
            manifest += 'blockloom-plugin-api = { path = "../blockloom-plugin-api" }\n'
        if name == "plugins/voxel":
            manifest += 'blockloom-plugin-api = { path = "../../blockloom-plugin-api" }\n'
            manifest += 'blockloom-plugin-sdk = { path = "../../blockloom-plugin-sdk" }\n'
            manifest += f'\n[[bin]]\nname = "voxel-mesh-cost-{variant}"\npath = "src/main.rs"\n'
        (root / name / "Cargo.toml").write_text(manifest)
    src = root / "plugins/voxel/src"
    shutil.copyfile(HERE / "mesh_cost.rs", src / "mesh_cost.rs")
    with (src / "lib.rs").open("a") as f:
        f.write("\npub mod mesh_cost;\n")
    (src / "main.rs").write_text("fn main() { blockloom_voxel::mesh_cost::run() }\n")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    env = {**os.environ, "CARGO_TARGET_DIR": str(target), "CARGO_INCREMENTAL": "0"}
    cmd = ["cargo", "build", "--release", "--offline", "--manifest-path", root / "Cargo.toml",
           "-p", "blockloom-voxel", "--bin", f"voxel-mesh-cost-{variant}",
           "--message-format=json-render-diagnostics"]
    if not revision:
        cmd.extend(["--features", "definitions"])
    # The working directory selects the same pinned toolchain for every revision.
    result = subprocess.check_output(cmd, cwd=ROOT, env=env, text=True)
    artifacts = (json.loads(line) for line in result.splitlines())
    binary, = [a["executable"] for a in artifacts if a.get("executable")]
    return Path(binary)


@contextlib.contextmanager
def worker(binary):
    with subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as proc:
        try:
            if proc.stdout.readline().strip() != "ready":
                raise RuntimeError(f"Could not start {binary}: check the build output")
            yield proc
        finally:
            proc.stdin.close()
    if proc.returncode:
        raise RuntimeError(f"{binary} exited with {proc.returncode}: check the measurement")


def sample(proc, case, variant):
    steps = 5 if case == "seam" else 7
    print(case, variant, steps, file=proc.stdin, flush=True)
    line = proc.stdout.readline().strip().split(",")
    if len(line) != len(FIELDS):
        raise RuntimeError(f"Incomplete sample for {case}: check the worker output")
    return tuple(map(int, line))


def compare(binaries, count, out, cases=CASES):
    writer = csv.writer(out)
    writer.writerow(("scene", "round", "version", *FIELDS))
    rng = random.Random(221)
    with contextlib.ExitStack() as stack:
        processes = {key: stack.enter_context(worker(binary)) for key, binary in binaries.items()}
        processes["defined"] = stack.enter_context(worker(binaries["current"]))
        for case in cases:
            order = list(binaries)
            if case.startswith("mix") or case == "seam":
                order.append("defined")
            times = {v: [] for v in order}
            size = fingerprint = None
            for i in range(-5, count):
                rng.shuffle(order)
                for variant in order:
                    row = sample(processes[variant], case, variant)
                    if size is None:
                        size = row[3:5]
                    if variant != "roadmap" and fingerprint is None:
                        fingerprint = row[5]
                    if row[3:5] != size or (variant != "roadmap" and row[5] != fingerprint):
                        raise ValueError(f"{case} {variant} output differs: check mesh buffers before comparing")
                    if i >= 0:
                        writer.writerow((case, i, variant, *row))
                        times[variant].append(row[0])
            for variant, samples in times.items():
                p95 = sorted(samples)[math.ceil(0.95 * count) - 1]
                print(case, variant, "median", round(statistics.median(samples)/1000, 2),
                      "p95", round(p95/1000, 2), "us", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--cpu", type=int, help="Pin just the measurement processes on Linux")
    parser.add_argument("--scene", choices=CASES, action="append", help="Repeat to select scenes")
    parser.add_argument("--skip-roadmap", action="store_true", help="Compare only with pre-solid")
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("Invalid sample count: choose at least one round")
    if args.output.exists():
        parser.error("Output file already exists: choose a new path")
    if args.cpu is not None and (
            not hasattr(os, "sched_getaffinity") or args.cpu not in os.sched_getaffinity(0)):
        parser.error("CPU unavailable: choose an allowed CPU on Linux or omit --cpu")
    with tempfile.TemporaryDirectory(prefix="voxel-mesh-") as temp:
        print(subprocess.check_output(["rustc", "-V"], cwd=ROOT, text=True).strip(), file=sys.stderr)
        bins = {k: stage(Path(temp) / k, v) for k, v in VERSIONS.items()
                if k != "roadmap" or not args.skip_roadmap}
        if args.cpu is not None:
            os.sched_setaffinity(0, {args.cpu})
        with args.output.open("x") as out:
            compare(bins, args.samples, out, args.scene or CASES)


if __name__ == "__main__":
    main()

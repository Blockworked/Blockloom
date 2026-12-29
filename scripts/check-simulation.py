#!/usr/bin/env python3
"""Profile trusted desktop game exports and verify which simulation path ran."""

import argparse
import json
import os
from pathlib import Path
import subprocess


def require(ok, path, fix):
    if not ok:
        raise SystemExit(f"Unexpected simulation profile in {path}: {fix}")


def verify(pack, profile, mode, path, no_compute):
    graph = pack["project"].get("simulation")
    require(profile["frames"] > 0, path, "check that the game kept running")
    if graph is None:
        require("simulation" not in profile, path, "remove the graph and rebuild the control")
        return "ordinary"

    row = profile.get("simulation")
    require(row, path, "use a player with simulation diagnostics")
    gpu = graph["gpu"] and mode == "gpu" and not no_compute
    cpu = not gpu and mode != "off" and graph["fallback"] == "Cpu"
    require(row["hidden"] == (not gpu and not cpu), path, "check the visibility policy")
    for expected, key in [(gpu, "gpu_checked_steps"), (cpu, "cpu_steps")]:
        count = row[key]
        if not expected:
            require(count == 0, path, f"check why the player reported {key}")
        elif any(n["op"]["kind"] == "Delay" for n in graph["nodes"]):
            require(count > 1, path, f"check that {key} advances after the first result")
        else:
            require(count == 1, path, f"check that the static graph runs once for {key}")

    if gpu or cpu:
        require(row["revision"] == pack["simulation_revision"], path, "rebuild the game and player together")
        require(row["publish_work_ms"], path, "check that a frame was published")
    else:
        require(not row["pending"] and row["publish_work_ms"] is None, path, "check for hidden work")
    latency = row["gpu_request_to_publish_ms"]
    if gpu:
        adapter = profile.get("adapter") or {}
        require(adapter.get("device_type") in ("DiscreteGpu", "IntegratedGpu"), path, "select a hardware GPU")
        require(latency and latency["p50"] > 0, path, "check the publication timestamps")
        return f'{row["gpu_checked_steps"]} checked GPU steps, median latency {latency["p50"]:.3f} ms'
    require(latency is None, path, "check for an unexpected GPU result")
    return f'{row["cpu_steps"]} CPU steps' if cpu else "hidden"


def profile_game(exe, pack, mode, path, no_compute):
    env = dict(os.environ, BLOCKLOOM_SIMULATION=mode, BLOCKLOOM_PROFILE_OUT=str(path),
               BLOCKLOOM_PROFILE_SECONDS="5", BLOCKLOOM_PROFILE_WARMUP="2",
               BLOCKLOOM_PROFILE_PASSES="0", BLOCKLOOM_PROFILE_VSYNC="0")
    log = path.with_suffix(".log")
    with log.open("wb") as stream:
        run = subprocess.run([exe], env=env, stdout=stream, stderr=subprocess.STDOUT, timeout=120)
    if run.returncode or not path.is_file():
        raise SystemExit(f"Could not profile {exe}: check {log}")
    profile = json.loads(path.read_bytes())
    status = verify(pack, profile, mode, path, no_compute)
    print(f'{path.name}  {exe.name}  {status}  median frame {profile["frame_ms"]["p50"]:.3f} ms', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("games", nargs="+", type=Path, help="exported game executables")
    parser.add_argument("--out", type=Path, required=True, help="new folder for JSON reports and logs")
    parser.add_argument("--trials", type=int, default=1, help="alternate GPU and CPU first across trials")
    parser.add_argument("--no-compute", action="store_true", help="expect a player without GPU compute")
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("Invalid trial count: choose a positive number")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    for trial in range(1, args.trials + 1):
        for game, exe in enumerate(args.games, start=1):
            exe = exe.resolve(strict=True)
            root = exe.parent
            if root.name == "MacOS":
                root = root.parent / "Resources"
            pack = json.loads((root / "game/game.pack").read_bytes())
            modes = ["gpu", "cpu"] if trial % 2 else ["cpu", "gpu"]
            if trial == 1:
                modes.append("off")
            if not pack["project"].get("simulation"):
                modes = ["auto"]
            for mode in modes:
                profile_game(exe, pack, mode, out / f"{game}-{trial}-{mode}.json", args.no_compute)


if __name__ == "__main__":
    main()

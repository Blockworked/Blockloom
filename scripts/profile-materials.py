#!/usr/bin/env python3
"""Time the native player with identical views and different closed field loads."""
import argparse
import json
import shutil
import subprocess
import time
import xml.etree.ElementTree as ET
from pathlib import Path
from material_display import CASES, private_display, trials


def video_mib(pid):
    if not shutil.which("nvidia-smi"):
        return None
    inventory = subprocess.run(["nvidia-smi", "-q", "-x"], capture_output=True, timeout=5)
    if inventory.returncode:
        return None
    for proc in ET.fromstring(inventory.stdout).iter("process_info"):
        if proc.findtext("pid") == str(pid):
            size = proc.findtext("used_memory", "").split()
            if size and size[-1] == "MiB":
                return int(size[0])
    return None


def sample(args, label, trial, seat):
    prefix = args.out / f"{trial}-{label}"
    summary = prefix.with_suffix(".json")
    pack = args.out / "packs" / f"{label}.pack"
    if prefix.exists():
        for saved in [prefix, summary, prefix.with_suffix(".log")]:
            if saved.exists():
                saved.rename(saved.with_name(saved.name + ".partial-" + str(time.time_ns())))
    env = dict(seat, BLOCKLOOM_PROFILE_OUT=str(summary),
               BLOCKLOOM_PROFILE_SECONDS=str(args.seconds),
               BLOCKLOOM_PROFILE_WARMUP=str(args.warmup),
               BLOCKLOOM_SERVER="direct", BLOCKLOOM_PROFILE_VSYNC="0",
               BLOCKLOOM_PROFILE_MEMORY="1" if args.memory else "0",
               BLOCKLOOM_DATA_DIR=str(prefix))
    prefix.mkdir()
    vram = []
    peak_kib = 0
    with prefix.with_suffix(".log").open("w") as log:
        with subprocess.Popen([args.bin / "blockloom-runtime", "--play", pack],
                              stdout=log, stderr=subprocess.STDOUT, env=env) as player:
            start = time.monotonic()
            try:
                while player.poll() is None:
                    try:
                        status = Path(f"/proc/{player.pid}/status").read_text()
                    except (FileNotFoundError, ProcessLookupError):
                        status = ""
                    for line in status.splitlines():
                        if line.startswith("VmHWM:"):
                            peak_kib = max(peak_kib, int(line.split()[1]))
                    used = video_mib(player.pid)
                    if used is not None:
                        vram.append(used)
                    if time.monotonic() - start > args.seconds + args.warmup + 120:
                        raise RuntimeError(f"{label} stalled, inspect {log.name}")
                    try:
                        player.wait(timeout=1)
                    except subprocess.TimeoutExpired:
                        pass
            finally:
                if player.poll() is None:
                    player.kill()
            if player.returncode or not summary.exists():
                raise RuntimeError(f"{label} failed, inspect {log.name}")
    stats = json.loads(summary.read_text())
    if stats["server"] != "direct" or not stats["frames"] or not stats["fixed_ms"]:
        raise RuntimeError(f"Missing native simulation data in {summary}")
    if args.adapter.lower() not in stats["adapter"]["name"].lower():
        raise RuntimeError(f"Different adapter in {summary}")
    if args.adapter and not stats["gpu_samples"]:
        raise RuntimeError(f"No completed GPU timestamps in {summary}")
    if stats.get("process_cpu_samples") != stats["frames"] or not stats.get("process_cpu_ms"):
        raise RuntimeError(f"Missing per-frame process CPU measurements: inspect {summary}")
    if args.seconds >= 105 and min(stats["materials"]["accepted"], stats["materials"]["calls"],
                                   stats["frames"], stats["gpu_samples"]) < 2000:
        raise RuntimeError(f"Insufficient samples for the long run: inspect {summary}")
    if args.memory and not stats.get("gpu_peak_bytes", {}).get("samples"):
        raise RuntimeError(f"No GPU allocation report in {summary}")
    material = stats.get("materials", {})
    expected = {"yard": 3, "sparse": 4099, "dense": 4099, "stress": 32768, "control": 32768,
                "sparse_control": 4099, "dense_control": 4099}
    if (material.get("cells") != expected[label] or not material.get("accepted")
            or material["refused"] or material["held"] or material["owed"]):
        raise RuntimeError(f"Missing or stalled field in {summary}")
    return dict(stats, label=label, trial=trial, video_mib=vram, peak_kib=peak_kib)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path, help="release directory with player and examples")
    parser.add_argument("out", type=Path, help="new results directory")
    parser.add_argument("--adapter", default="", help="require an adapter name substring")
    parser.add_argument("--seconds", default=12, type=float)
    parser.add_argument("--warmup", default=3, type=float)
    parser.add_argument("--runs", default=4, type=int)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--reuse-packs", type=Path, metavar="RUN",
                        help="copy the seven checked packs from an earlier run of this same build")
    parser.add_argument("--memory", action="store_true", help="also sample GPU allocations")
    args = parser.parse_args()
    if args.runs < 1 or args.seconds <= 0 or args.warmup < 0:
        parser.error("Invalid duration: choose positive runs and seconds and a nonnegative warmup")
    args.out = args.out.resolve()
    args.bin = args.bin.resolve()
    bench = args.bin / "examples/material_bench"
    packs = args.out / "packs"
    if not args.resume:
        args.out.mkdir()
        if args.reuse_packs:
            packs.mkdir()
            for case in CASES:
                shutil.copyfile(args.reuse_packs / "packs" / f"{case}.pack", packs / f"{case}.pack")
        else:
            subprocess.run([bench, "packs", packs], check=True)
    path = args.out / "runs.jsonl"
    config = dict(seconds=args.seconds, warmup=args.warmup, adapter=args.adapter, memory=args.memory)
    done, order = trials(path, args.resume, args.runs, config, args.bin / "blockloom-runtime",
                         packs, [bench, Path(__file__), Path(__file__).with_name("material_display.py")])
    if args.reuse_packs:
        source = json.loads((args.reuse_packs / "runs.config.json").read_text())
        current = json.loads(path.with_suffix(".config.json").read_text())
        if source["sha256"] != current["sha256"]:
            raise RuntimeError("Different benchmark, player or packs: start a new allocation run")
    def view(row):
        return [row[k] for k in ["adapter", "resolution", "msaa", "mode", "vsync"]]
    settings = view(done[0]) if done else None
    if not order:
        return
    with private_display(args.out) as seat, path.open("a") as report:
        for trial, label in order:
            data = sample(args, label, trial, seat)
            current = view(data)
            if settings and current != settings:
                raise RuntimeError("Player settings changed between runs")
            settings = current
            print(json.dumps(data), file=report, flush=True)
            print(trial, label, data["frames"], data["frame_ms"], flush=True)


if __name__ == "__main__":
    main()

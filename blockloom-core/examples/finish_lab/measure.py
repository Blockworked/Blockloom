"""Serial release measurements on an otherwise idle GPU and private X11."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import signal
import statistics
import subprocess as sp
import time

MODES = ("pbr", "view", "lit", "cosine")
SIZES = ((1920, 1080), (3840, 2160))


def event(**data):
    with (root/"events.jsonl").open("a") as stream:
        print(json.dumps(dict(utc=datetime.now(timezone.utc).isoformat(), **data)), file=stream)


def interrupted(sig, _):
    event(supervisor_signal=sig)
    raise SystemExit(128+sig)


def idle():
    if args.rc6:
        start = time.monotonic()
        before = int(args.rc6.read_text())
        time.sleep(1.5)
        delta = int(args.rc6.read_text())-before
        ratio = delta / ((time.monotonic()-start)*1000)
        event(rc6_idle=ratio)
        return ratio >= .98
    # Distinguish the display compositor from another renderer.
    samples = []
    for _ in range(2):
        report = sp.check_output(["nvidia-smi", "pmon", "-i", "0", "-c", "1"], text=True)
        clients = {}
        for line in report.splitlines():
            fields = line.split()
            if not fields or fields[0] != "0":
                continue
            name = fields[-1]
            if name.startswith(("kwin", "Xwayland", "plasmashell")):
                continue
            clients[name] = clients.get(name, 0) + int(fields[3].replace("-", "0"))
        samples.append(clients)
        if sum(clients.values()) > 5 or any("blockloom-runti" in k or ".blockloom-play" in k for k in clients):
            event(waiting=True, clients=clients)
            return False
        time.sleep(.5)
    event(idle=samples)
    return True


def competing_player(pid):
    others = set(sp.run(["pgrep", "-x", "blockloom-runti|.blockloom-play"],
                        capture_output=True, text=True).stdout.split()) - {str(pid)}
    if not others:
        return False
    for other in others:
        try:
            argv = Path("/proc", other, "cmdline").read_bytes().split(b"\0")
        except OSError:
            return True
        if argv[1:2] != [b"--test"] or b"--check-adapter" in argv:
            return True
    # Headless test jobs share the executable. Check the actual GPU client list.
    report = sp.check_output(["nvidia-smi", "pmon", "-i", "0", "-c", "1"], text=True)
    return any(fields[1] in others for line in report.splitlines()
               if len(fields := line.split()) >= 2 and fields[0] == "0")


def attempt(mode, size, name, memory):
    while not idle():
        time.sleep(1)
    folder = root / name
    folder.mkdir()
    stats = folder/"stats.json"
    env = dict(os.environ, BLOCKLOOM_PROFILE_SECONDS="8" if memory else "6",
               BLOCKLOOM_PROFILE_WARMUP="5", BLOCKLOOM_PROFILE_OUT=str(stats),
               BLOCKLOOM_PROFILE_VSYNC="0", BLOCKLOOM_PROFILE_MEMORY=str(int(memory)),
               BLOCKLOOM_TRACE_FINISH="1")
    for flag in ("COMPARE_COSINE", "PLAIN_MATERIALS"):
        env.pop("BLOCKLOOM_"+flag, None)
    if mode == "cosine":
        env["BLOCKLOOM_COMPARE_COSINE"] = "1"
    pack = args.gallery / (("lit" if mode == "cosine" else mode)+".pack")
    log = folder/"player.log"
    print(name, flush=True)
    with log.open("wb") as file:
        p = sp.Popen([args.player.resolve(), "--play", pack.resolve()], stdout=file, stderr=file, env=env)
        event(name=name, pid=p.pid)
        try:
            end = time.monotonic()+20
            while time.monotonic() < end and p.poll() is None:
                windows = sp.run(["xdotool","search","--onlyvisible","--pid",str(p.pid)],
                                 capture_output=True).stdout.split()
                if windows:
                    sp.check_call(["xdotool","windowsize",windows[0],*map(str,size)])
                    break
                time.sleep(.08)
            deadline = time.monotonic()+90
            overlap = False
            while time.monotonic() < deadline:
                try:
                    p.wait(timeout=1)
                    break
                except sp.TimeoutExpired:
                    if not args.rc6 and competing_player(p.pid):
                        overlap = True
            if p.poll() is None:
                raise TimeoutError(name)
        finally:
            if p.poll() is None:
                event(name=name, interrupted=True)
                p.terminate()
                p.wait(timeout=15)
            event(name=name, exit=p.returncode)
    assert p.returncode == 0, log
    if overlap:
        event(name=name, excluded="concurrent player")
        folder.rename(root/f"excluded-{name}-{p.pid}")
        return None
    assert stats.is_file(), log
    result = json.loads(stats.read_text())
    text = log.read_text()
    assert p.returncode == 0 and result["resolution"] == list(size)
    if args.rc6:
        assert "Intel" in result["adapter"]["name"]
    assert result["gpu_samples"] > 0 and result["seconds"] >= (8 if memory else 6)
    assert not result["vsync"] and "built 31 actors" in text
    assert "ERROR" not in text and "panicked" not in text
    assert ("LOOM_COSINE" in text) == (mode == "cosine")
    assert text.count("Finish pipeline") == int(mode != "pbr")
    if memory:
        assert result["gpu_peak_bytes"]["samples"] > 0
    event(name=name, verified=True)
    return result


def run(mode, size, name, memory):
    if name in verified:
        return json.loads((root/name/"stats.json").read_text())
    while True:
        result = attempt(mode, size, name, memory)
        if result is not None:
            return result


def measure():
    for size in SIZES:
        samples = {mode: [] for mode in MODES}
        for i in range(5):
            start = i % len(MODES)
            for mode in MODES[start:] + MODES[:start]:
                samples[mode].append(run(mode, size, f"{size[1]}-{i}-{mode}", False))
        summary = {}
        for mode, rows in samples.items():
            medians = [r["gpu_ms"]["p50"] for r in rows]
            mem = run(mode, size, f"{size[1]}-memory-{mode}", True)
            summary[mode] = dict(gpu_median_ms=statistics.median(medians),
                                 gpu_p95_ms=statistics.median(r["gpu_ms"]["p95"] for r in rows),
                                 run_range_ms=[min(medians), max(medians)],
                                 stdev_ms=statistics.stdev(medians),
                                 frame_median_ms=statistics.median(r["frame_ms"]["p50"] for r in rows),
                                 frame_p95_ms=statistics.median(r["frame_ms"]["p95"] for r in rows),
                                 gpu_samples=[r["gpu_samples"] for r in rows],
                                 memory=mem["gpu_peak_bytes"])
        (root/f"{size[1]}.json").write_text(json.dumps(summary, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ("player", "gallery", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--resume", action="store_true", help="Reuse verified runs in an unchanged gallery")
    parser.add_argument("--rc6", type=Path, help="Intel GT rc6_residency_ms file for the selected Intel ICD")
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=args.resume)
    verified = set()
    for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, interrupted)
    with args.player.open("rb") as binary:
        sha = hashlib.file_digest(binary, "sha256").hexdigest()
    inputs = hashlib.sha256()
    for path in sorted([args.gallery/f"{m}.pack" for m in MODES[:3]] +
                       list((args.gallery/"assets").glob("*.glb"))):
        inputs.update(path.name.encode())
        inputs.update(path.read_bytes())
    gallery_sha = inputs.hexdigest()
    if args.resume:
        events = [json.loads(line) for line in (root/"events.jsonl").read_text().splitlines()]
        if events[0]["sha256"] != sha:
            raise ValueError("Player changed: start a new series")
        if events[0].get("gallery") != gallery_sha or events[0].get("rc6") != str(args.rc6):
            raise ValueError("Gallery or adapter selection changed: start a new series")
        verified = {e["name"] for e in events if e.get("verified")}
        for e in reversed(events):
            if "pid" in e and "name" in e and e["name"] not in verified:
                folder = root/e["name"]
                if folder.exists():
                    folder.rename(root/f"interrupted-{folder.name}-{e['pid']}")
    event(pid=os.getpid(), sha256=sha, gallery=gallery_sha, rc6=str(args.rc6))
    measure()
    event(complete=True)

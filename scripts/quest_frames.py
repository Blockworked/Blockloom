#!/usr/bin/env python3
"""Summarize an Android threadtime log without connecting to the headset."""

import argparse
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path
import re
from statistics import median
import sys


LINE = re.compile(r"\S+ +(\d+):(\d+):([\d.]+) +(\d+) +\d+ +\w +(.+)")
STATE = re.compile(r"blockloom-runtime/.*OpenXR session (\w+)")
FRAME = re.compile(r"VrApi *: FPS=(\d+)/(\d+),.*?,Tear=(\d+),.*?,Stale=(\d+)")
FAULT = re.compile(
    r"GPU hang detected|gpu timeout ctx|gpu syncpoint deadlock|preemption fault|"
    r"VK_ERROR_DEVICE_LOST|XR_ERROR_GRAPHICS_DEVICE_INVALID|blockloom: panic|"
    r"wgpu.*validation error",
    re.IGNORECASE,
)
SUBMISSION = re.compile(r"xrEndFrame frameTransaction failure|failed to end frame", re.IGNORECASE)


@dataclass
class Interval:
    pid: int
    start: float
    begin_delay_ms: int | None = None
    submission_failures: int = 0
    cursor_errors: int = 0
    stop_delay_ms: int | None = None
    last_stall: float | None = None
    repeated_stall: bool = False
    # Keep a separate set of samples when the user changes graphics mode.
    groups: dict = field(default_factory=lambda: defaultdict(list))


def measurements(lines):
    active = {}
    last = {}
    ready = {}
    beginning = {}
    stopping = {}
    intervals = []
    faults = 0
    for line in lines:
        match = LINE.match(line)
        if not match:
            continue
        hour, minute, second, pid, message = match.groups()
        if message.startswith("RustStdoutStderr"):
            continue
        now = int(hour) * 3600 + int(minute) * 60 + float(second)
        pid = int(pid)
        if FAULT.search(message):
            faults += 1
        if state := STATE.search(message):
            if state[1] == "READY":
                ready[pid] = now
            elif state[1] in {"STOPPING", "IDLE", "EXITING", "LOSS_PENDING"}:
                ready.pop(pid, None)
                beginning.pop(pid, None)
            if state[1] == "STOPPING" and pid in last:
                stopping[pid] = (last.pop(pid), now)
            if state[1] != "FOCUSED":
                active.pop(pid, None)
            elif pid not in active:
                stopping.pop(pid, None)
                active[pid] = Interval(pid, now, beginning.pop(pid, None))
                last[pid] = active[pid]
                intervals.append(active[pid])
        elif pid in ready and "xrBeginSession [start]" in message:
            beginning[pid] = round((now - ready.pop(pid)) % 86400 * 1000)
        elif pid in stopping and "xrEndSession [start]" in message:
            interval, stopped = stopping.pop(pid)
            interval.stop_delay_ms = round((now - stopped) % 86400 * 1000)
        elif pid not in active:
            continue
        elif SUBMISSION.search(message):
            active[pid].submission_failures += 1
        elif "Unable to ungrab cursor" in message:
            active[pid].cursor_errors += 1
        elif frame := FRAME.match(message):
            fps, hz, tears, stale = map(int, frame.groups())
            if hz:
                interval = active[pid]
                age = (now - interval.start) % 86400
                phase = "first 3 s" if age <= 3 else "after 3 s"
                interval.groups[phase, hz].append((fps, tears, stale))
                # VrApi normally reports once a second. Ignore the partial sample at focus.
                if age > 3 and (fps < hz * 0.40 or stale > hz * 0.55):
                    if interval.last_stall is not None and 0 < age - interval.last_stall < 1.5:
                        interval.repeated_stall = True
                    interval.last_stall = age
                else:
                    interval.last_stall = None
    return intervals, faults


def report(lines, check=False):
    intervals, faults = measurements(lines)
    print(f"Focused intervals {len(intervals)}, fault messages in capture {faults}")
    for index, interval in enumerate(intervals, start=1):
        print(f"Focus {index}, PID {interval.pid}")
        if interval.begin_delay_ms is not None:
            print(f"  READY to xrBeginSession {interval.begin_delay_ms} ms")
        if interval.stop_delay_ms is not None:
            print(f"  STOPPING to xrEndSession {interval.stop_delay_ms} ms")
        if interval.repeated_stall:
            print("  Repeated stalls after startup")
        if interval.submission_failures or interval.cursor_errors:
            print(
                f"  Frame submission failures {interval.submission_failures}, "
                f"cursor errors {interval.cursor_errors}"
            )
        if not interval.groups:
            print("  No compositor samples")
        for (phase, hz), rows in interval.groups.items():
            fps, tears, stale = zip(*rows)
            print(
                f"  {phase}, {hz} Hz, {len(rows)} samples, "
                f"FPS min/median/max {min(fps)}/{median(fps):g}/{max(fps)}, "
                f"stale {sum(stale)}, tears {sum(tears)}"
            )
    if faults:
        raise SystemExit("Possible runtime or GPU fault: check the captured log")
    if not any(interval.groups for interval in intervals):
        raise SystemExit("No focused frames: capture logcat from before the game launches")
    if check:
        if any(interval.repeated_stall for interval in intervals):
            raise SystemExit("Repeated stalls: review the frame log before testing further")
        if not any(phase == "after 3 s" for item in intervals for phase, _ in item.groups):
            raise SystemExit("Only startup frames: check a longer capture")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path, nargs="?", help="logcat file (defaults to stdin)")
    parser.add_argument("--check", action="store_true", help="fail on repeated stalls or startup alone")
    args = parser.parse_args()
    if args.log is None:
        report(sys.stdin, args.check)
    else:
        with args.log.open(errors="replace") as log:
            report(log, args.check)

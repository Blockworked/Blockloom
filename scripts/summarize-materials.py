#!/usr/bin/env python3
"""Check native material coverage and report per-run tails without pooling frames."""
import argparse
import json
from collections import defaultdict
from math import ceil, isfinite
from pathlib import Path
from statistics import median
from material_display import CASES

RANKS = ("p50", "p95", "p99")


def require(condition, explanation):
    if not condition:
        raise ValueError(explanation)


def rows(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def spread(values):
    data = list(values)
    require(data and all(isfinite(x) for x in data), "Missing or nonfinite observations")
    return [round(v, 6) for v in (min(data), median(data), max(data))]


def quantiles(data):
    data = sorted(data)
    return [data[ceil(len(data) * p / 100) - 1] / 1e6 for p in (50, 95, 99)]


def times(observations):
    data = list(observations)
    require(all(len(t) == 3 and 0 < t[0] <= t[1] <= t[2] for t in data), "Bad quantiles")
    return dict(zip(RANKS, map(spread, zip(*data)), strict=True))


def timed(data, key):
    return times([value / 1e6 for value in row[key]] for row in data)


def tiers(result):
    p95, p99 = result["p95"][2], result["p99"][2]
    return {"within_1_2_ms": p95 <= 1 and p99 <= 2, "within_2_4_ms": p95 <= 2 and p99 <= 4}


def solver(args):
    floor = 1 if args.pilot else 2000
    groups = defaultdict(list)
    for row in rows(args.kernel):
        if "growth" in row:
            groups["checkpoint"].append(row)
        elif "stock_percent" in row:
            groups[f"wicking/{row['stock_percent']}"].append(row)
        else:
            kind = "coupled" if row["thermal"] else "water"
            groups[f"{row['side']}/{kind}/{row['pattern']}/{row['percent']}"].append(row)
    checkpoint, = groups.pop("checkpoint")
    require((checkpoint["admitted"], checkpoint["held"], checkpoint["behind"]) == (100, 20, 0),
            "Invalid checkpoint frontier")
    water = {f"scattered/{p}" for p in (0, 1, 10, 50, 100)} | {"layer/10", "columns/10"}
    expected = {f"{n}/water/{case}" for n in (16, 32) for case in water}
    expected.update(f"{n}/coupled/{pattern}/{p}" for n in (16, 32)
                    for pattern in ("scattered", "advective") for p in (1, 100))
    expected.update(("wicking/1", "wicking/100"))
    require(set(groups) == expected, "Incomplete kernel comparison")
    for row in rows(args.edits):
        groups[f"edits/{row['neighbors']}/{row['edits']}"].append(row)
    expected.update(f"edits/{n}/{e}" for n in (0, 1, 4) for e in (1, 10, 100))
    require(set(groups) == expected, "Incomplete seam and edit comparison")
    report = {}
    for key, data in groups.items():
        require([r["run"] for r in data] == list(range(args.runs)), f"Incomplete trials for {key}")
        require(all(r.get("steps", r.get("intervals")) >= floor for r in data), f"Short run for {key}")
        if key.startswith("wicking/"):
            err = max(r["worst_l1"] for r in data)
            shift = max(r["max_onset_shift"] for r in data)
            missing = sum(r["different_onset_existence"] for r in data)
            result = dict(field_ms=timed(data, "field_ns"), stock_ms=timed(data, "wicking_ns"),
                          max_l1=err, onset_shift=shift, unmatched=missing,
                          numerical_pass=err < .02 and shift <= 1 and missing == 0)
        elif key.startswith("edits/"):
            for r in data:
                batches, extra = divmod(r["intervals"], 100)
                require(not extra and len(r["drain_cpu_ns"]) == batches
                        and len(r["load_us"]) == batches + 1 and r["pending_end"] == 0
                        and r["pending_max"] == 100 and r["held_including_warmup"] == 900 * (1 + batches),
                        f"Bad debt or reopen counts for {key}")
            result = dict(command_ms=timed(data, "command_ns"), combined_ms=timed(data, "combined_ns"),
                          ready_service_ms=timed(data, "ready_to_commit_cpu_ns"),
                          drain_ms=spread(v / 1e6 for r in data for v in r["drain_cpu_ns"]),
                          reopen_ms=spread(v / 1000 for r in data for v in r["load_us"][1:]),
                          log_max=max(r["log_high_bytes"] for r in data))
        else:
            result = dict(fast_ms=timed(data, "fast_ns"), full_ms=timed(data, "full_ns"),
                          changed=spread(r["changed"] for r in data),
                          reload_ms=spread(r["reload_us"] / 1000 for r in data),
                          bytes={k: max(r[k] for r in data) for k in
                                 ["plan", "resident", "scratch", "recipe", "state"]})
        if not args.pilot and not key.startswith("wicking/"):
            result.update(tiers(result.get("fast_ms", result.get("combined_ms"))))
        report[key] = result
    memory = {r["label"]: r for r in rows(args.heap)}
    require(set(memory) == {"empty", "16/1", "16/100", "32/1", "32/100", "edits"}, "Incomplete heap data")
    for r in memory.values():
        if r["kernel"]:
            r["scratch_and_catch_up_peak"] = (r["kernel"]["scratch"] + r["save_held"]["retained"]
                                               + r["queue_bytes"] + r["catch_up"]["peak"])
    volumes = {64**3:64, 128**3:128}
    stress, cuts = {}, defaultdict(list)
    for r in rows(args.stress):
        size = volumes[r["independent_cells"]]
        label = f"{r['pattern']}/{r['percent']}"
        control = groups[f"32/water/{label}"][r["run"]]
        require(r["steps"] >= floor and (args.pilot or r["steps"] == control["steps"]),
                f"Short stress run for {size}/{label}")
        if r["steps"] == control["steps"]:
            require(r["changed"] == control["changed"] * (size // 32)**3, "Stress activity disagrees")
        cuts[f"{size}/{label}"].append(r)
    require(set(cuts) == {f"{n}/{case}" for n in (64, 128) for case in water},
            "Incomplete stress coverage")
    for label, data in cuts.items():
        require([r["run"] for r in data] == list(range(args.runs)), f"Missing stress run for {label}")
        time = timed(data, "elapsed_ns")
        stress[label] = dict(elapsed_ms=time, changed=spread(r["changed"] for r in data),
                             bytes={k:max(r[k] for r in data) for k in ["resident", "plan", "scratch"]})
        if not args.pilot:
            stress[label]["within_2_4_ms"] = tiers(time)["within_2_4_ms"]
    pairs = defaultdict(list)
    for r in rows(args.paired):
        size = volumes[r["independent_cells"]]
        label = f"{size}/{r['pattern']}/{r['percent']}"
        require(r["steps"] >= (1 if args.pilot else 128)
                and r["fast_median_ns"] > 0 and r["general_median_ns"] > 0,
                f"Bad paired sample for {label}")
        pairs[label].append(r)
    require(pairs.keys() == cuts.keys(), "Missing paired group comparison")
    for label, data in pairs.items():
        require([r["run"] for r in data] == list(range(args.runs)), f"Missing paired run for {label}")
        stress[label]["paired_medians_ms"] = {
            mode: spread(r[f"{mode}_median_ns"] / 1e6 for r in data) for mode in ("fast", "general")}
    return dict(workloads=report, heap=memory, checkpoint=checkpoint, stress=stress)


def series(folder, name, runs):
    config = json.loads((folder / f"{name}.config.json").read_text())
    data = rows(folder / f"{name}.jsonl")
    order = [(t, CASES[(t + k) % len(CASES)]) for t in range(runs) for k in range(len(CASES))]
    require([(r["trial"], r["label"]) for r in data] == order, f"Partial or reordered log in {folder}")
    return config, {case: [r for r in data if r["label"] == case] for case in CASES}


def transfers(args):
    from material_lock_oracle import snapshot, verify

    require(__debug__, "Disabled replay checks: run without -O")
    data = rows(args.folder / "pairs.jsonl")
    order = [(i, hint) for i in range(args.runs)
             for hint in (("read", "evict") if i % 2 else ("evict", "read"))]
    require([(r["pair"], r["hint"]) for r in data] == order, "Missing or reordered first loads")
    view = None
    for r in data:
        folder = args.folder / f"{r['pair']}-{r['hint']}"
        trial = json.loads((folder / "heat.json").read_text())
        current = {k: trial[k] for k in ("adapter", "resolution", "mode", "msaa", "vsync", "server")}
        require(view is None or view == current, "Changed player during load tests")
        view = current
        m = trial["materials"]
        require(m["mass_accepted"] == 1 and not m["refused"] and not m["owed"] and trial["gpu_samples"]
                and m["mass_thread"] == [r["stage"], r["readback"]]
                and not r["stage"]["readback"] and r["readback"]["readback"]
                and all(trial[k] == r[k] for k in ("main_ms", "frame_ms")), f"Bad profile in {folder}")
        replay = verify([snapshot(args.folder / "cold.world"), snapshot(folder / "recovered.world"),
                         snapshot(folder / "loaded.world")])
        require(replay == r["replay"], f"Different transfer history in {folder}")
    report = {}
    for hint in ("read", "evict"):
        trials = [r for r in data if r["hint"] == hint]
        result = dict(max_frame_ms=spread(r["frame_ms"]["max"] for r in trials))
        for part in ("stage", "readback"):
            result[part] = {k: spread(r[part][k] for r in trials) for k in
                            ("elapsed_ms", "cpu_ms", "minor_faults", "major_faults",
                             "voluntary_switches", "involuntary_switches")}
        report[hint] = result
    return dict(view=view, first_load=report)


def display(args):
    perf, frames = series(args.player, "runs", args.runs)
    inputs, keys = series(args.inputs, "interactions", args.runs)
    memory, peaks = series(args.memory, "runs", args.memory_runs)
    require(memory["settings"]["memory"], "Missing allocation sampling")
    for name, digest in inputs["sha256"].items():
        if name != "material-input.py":
            require(perf["sha256"].get(name) == digest, f"Inputs used different {name}")
    require(perf["sha256"] == memory["sha256"],
            "Memory and player inputs differ: repeat with --reuse-packs pointing to the allocation run")
    count = inputs["settings"]["count"]
    if not args.pilot:
        require(count >= 2000 and not perf["settings"]["memory"] and perf["settings"]["warmup"] >= 5
                and perf["settings"]["seconds"] >= 105, "Invalid long-run settings")
    first = frames["yard"][0]
    settings = {k: first[k] for k in ["adapter", "resolution", "msaa", "mode", "vsync", "server"]}
    report = {}
    for case in CASES:
        data, events = frames[case], keys[case]
        for r in data + peaks[case]:
            m = r["materials"]
            require(all(r[k] == v for k, v in settings.items()), f"Changed player settings in {case}")
            require(m["held"] == m["refused"] == m["owed"] == 0, f"Lost or deferred work in {case}")
        for r in data:
            require(r["process_cpu_samples"] == r["frames"], f"Missing CPU samples for {case}")
            require(min(r["materials"]["accepted"], r["materials"]["calls"], r["frames"], r["gpu_samples"]) >=
                    (1 if args.pilot else 2000), f"Short sample for {case}")
        for r in events:
            require(len(r["ns"]) == len(r["control_ns"]) == count and r["size"] == first["resolution"]
                    and quantiles(r["ns"]) == r["ms"], f"Missing or inconsistent response for {case}")
        result = {key: times([r[key][rank] for rank in RANKS] for r in data)
                  for key in ("main_ms", "process_cpu_ms", "frame_ms", "fixed_ms", "gpu_ms")}
        result.update(living_ms=times([r["materials"]["living_ms"][p] for p in RANKS] for r in data),
                      meter_ms=times(r["ms"] for r in events),
                      button_ms=times(quantiles(r["control_ns"]) for r in events),
                      frames=sum(r["frames"] for r in data), gpu_samples=sum(r["gpu_samples"] for r in data),
                      accepted=sum(r["materials"]["accepted"] for r in data),
                      calls=sum(r["materials"]["calls"] for r in data),
                      debt_peak=max(r["materials"]["peak_debt"] for r in data),
                      fps=spread(r["fps"] for r in data),
                      peak_mib=spread(r["peak_kib"]/1024 for r in data),
                      video_mib=spread(max(r["video_mib"]) for r in data if r["video_mib"]),
                      gpu_bytes={k:max(r["gpu_peak_bytes"][k] for r in peaks[case])
                                 for k in ("allocated","reserved","targets")})
        control = {"sparse":"sparse_control","dense":"dense_control","stress":"control"}.get(case)
        for base in ["yard"] + ([control] if control else []):
            if case == base:
                continue
            delta = {k: spread(r[k]["p99"] - b[k]["p99"] for r,b in zip(data,frames[base]))
                     for k in ("main_ms", "process_cpu_ms", "frame_ms", "gpu_ms")}
            delta["meter_ms"] = spread(r["ms"][2] - b["ms"][2] for r,b in zip(events,keys[base]))
            delta["frame_p95_ms"] = spread(r["frame_ms"]["p95"] - b["frame_ms"]["p95"]
                                            for r,b in zip(data,frames[base]))
            result[f"delta_vs_{base}"] = delta
        if not args.pilot:
            result.update(tiers(result["living_ms"]))
            result["within_foreground"] = result["main_ms"]["p99"][2] <= 12
            if case != "yard":
                result["within_extra_frame"] = result["delta_vs_yard"]["meter_ms"][2] <= 1000/60
        report[case] = result
    return dict(view=settings, player=perf, inputs=inputs, workloads=report)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--pilot", action="store_true", help="allow short descriptive runs")
    methods = parser.add_subparsers(dest="method", required=True)
    cpu = methods.add_parser("solver")
    for item in ("kernel", "edits", "stress", "heap", "paired"):
        cpu.add_argument(item, type=Path)
    gpu = methods.add_parser("display")
    for item in ("player", "inputs", "memory"):
        gpu.add_argument(item, type=Path)
    gpu.add_argument("--memory-runs", type=int, default=1)
    methods.add_parser("transfers").add_argument("folder", type=Path)
    args = parser.parse_args()
    require(args.runs >= (1 if args.pilot else 10), "Use at least ten runs or mark this as a pilot")
    data = {"solver": solver, "display": display, "transfers": transfers}[args.method](args)
    print(json.dumps(dict(pilot=args.pilot, runs=args.runs, ranges=["min","median","max"], **data),
                     indent=2, allow_nan=False))


if __name__ == "__main__":
    main()

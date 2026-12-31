"""Score frozen proposals including rejects, then run every admitted native encounter."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from reference import score_family, score_motion

GROUPS = {
    "Smooth": (12, ["Key delivery"]),
    "Cubic": (12, ["Key delivery"]),
    "Planar": (12, ["Key delivery"]),
    "Crawler": (24, ["Marsh crossing"]),
    "Wader": (24, ["Marsh crossing"]),
    "Lift": (12, ["Live response", "Unload and return"]),
    "Store": (12, ["Live response", "Unload and return"]),
}


def witness(exe, directory, form, seed, habitat, recipe):
    command = [exe, "witness", form, str(seed), habitat, directory]
    if form in ("Lift", "Store"):
        command.append(recipe)
    sp.run(command, check=True, timeout=60)
    data = json.loads((directory / "witness.json").read_bytes())
    return data


def run_case(opts, form, seed, habitat, root):
    socket = form in ("Lift", "Store")
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        p = Path(tmp)
        data = witness(opts.kit, p / "a", form, seed, habitat, opts.recipe)
        draw = data.pop("draw_us")
        check = data.pop("check_us")
        digest = hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest()
        failure = score_family(data["spec"]) if socket else score_motion(form, data)
        rejected = bool(data["reason"])
        pack = p / "a/game.pack"
        if pack.is_file() == rejected:
            raise RuntimeError("admission and pack disagree")
        row = dict(form=form, habitat=habitat, sample=seed,
                   generation_us=draw, validation_us=check, reason=data["reason"] or "",
                   reference=failure, decision="agree" if rejected == bool(failure) else
                   "false reject" if rejected else "false accept",
                   encounter="not admitted" if rejected else "skipped",
                   native_ms="", ticks="", replay="", proposed_sha256=digest)
        if opts.replay:
            other = witness(opts.kit, p / "b", form, seed, habitat, opts.recipe)
            other.pop("draw_us")
            other.pop("check_us")
            if other != data:
                raise AssertionError((form, habitat, seed, "non-deterministic geometry"))
            row["replay"] = "identical"
        if rejected or opts.static:
            return row
        start = time.monotonic_ns()
        try:
            result = sp.run([opts.player, "--test", pack, "--ticks", "1000"],
                            check=False, capture_output=True, text=True, timeout=100)
            row["native_ms"] = round((time.monotonic_ns()-start)/1e6, 3)
            verdicts = [json.loads(line) for line in result.stdout.splitlines()
                        if line.startswith("{")]
            names = sorted(v["name"] for v in verdicts)
            if result.returncode or names != sorted(GROUPS[form][1]) or not all(v["passed"] and
                   v["ticks"] > 0 for v in verdicts):
                row["encounter"] = "failed"
                print(form, seed, habitat, verdicts, result.stderr[-500:], flush=True)
            else:
                row["encounter"] = "completed"
            row["ticks"] = "/".join(str(v["ticks"]) for v in verdicts)
        except sp.TimeoutExpired:
            row["encounter"] = "timeout"
        return row


def main(opts):
    with tempfile.TemporaryDirectory() as root, opts.out.open("x") as output:
        os.environ["BLOCKLOOM_DATA_DIR"] = root
        writer = None
        total = failures = 0
        for form, (limit, _) in GROUPS.items():
            if opts.form and form not in opts.form:
                continue
            family = form in ("Lift", "Store")
            habitats = ["original", "inlet"] + (["narrows"] if family else [])
            for habitat in habitats:
                if opts.habitat and habitat not in opts.habitat:
                    continue
                for seed in ["control", *range(limit)]:
                    row = run_case(opts, form, seed, habitat, root)
                    if not writer:
                        writer = csv.DictWriter(output, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    output.flush()
                    total += 1
                    if row["encounter"] in ("failed", "timeout") or (seed == "control" and row["reason"]):
                        failures += 1
                print(f"{total} checked through {form} {habitat}, {failures} failures", flush=True)
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kit", type=Path)
    parser.add_argument("player", type=Path)
    parser.add_argument("recipe", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--form", action="append", choices=GROUPS)
    parser.add_argument("--habitat", action="append")
    parser.add_argument("--replay", action="store_true")
    parser.add_argument("--static", action="store_true")
    main(parser.parse_args())

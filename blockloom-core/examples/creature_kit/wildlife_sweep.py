#!/usr/bin/env python3
"""Audit saved art and run the actual branch player. Keep deliberate faults out of yield."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess as sp
from tempfile import TemporaryDirectory
import time

from audit_surface import check

BOOKS = Path(__file__).resolve().parent / "books"
SEEDS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 25]
FORMS = ["keywing-smooth", "keywing-grid", "keywing-paper", "crawler"]
NEGATIVES = ["Move target", "Narrow gate", "Dislodge handle"]


def build(kit, source, folder, sample):
    extra = [] if sample == "authored" else [str(sample)]
    proc = sp.run([kit, "wildlife", source, folder, "play", "bare", *extra],
                  capture_output=True, text=True, timeout=120)
    report = {}
    for line in proc.stdout.splitlines():
        if line.startswith("{"):
            report.update(json.loads(line))
    if proc.returncode:
        if (folder/"game.pack").exists() or proc.returncode != 1 or "Error:" not in proc.stderr:
            raise RuntimeError((sample, proc.returncode, proc.stderr[-1000:]))
        return report, proc.stderr.strip(), ""
    h = hashlib.sha256()
    for filename in sorted((folder/"assets/creatures").glob("**/*")):
        if filename.is_file():
            h.update(filename.name.encode())
            h.update(filename.read_bytes())
    return report, "", h.hexdigest() if sample != "control" else ""


def play(player, folder, name):
    start = time.monotonic_ns()
    result = sp.run([player, "--test", folder/"game.pack", "--project-dir", folder,
                     "--ticks", "1000", "--name", name],
                    capture_output=True, text=True, timeout=90)
    elapsed = round((time.monotonic_ns()-start)/1e6, 3)
    tests = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
    if (result.returncode or len(tests) != 1 or tests[0]["name"] != name
            or not tests[0]["passed"] or tests[0]["ticks"] <= 0):
        return {"encounter": "failed", "reason": (str(tests) + result.stderr[-120:]).strip(),
                "native_ms": elapsed}
    return {"encounter": "completed", "ticks": tests[0]["ticks"], "native_ms": elapsed}


def run(opts, form, sample, root):
    source = BOOKS / (form+".json")
    directory = root/"primary"
    record, error, digest = build(opts.kit, source, directory, sample)
    row = dict(form=form, sample=sample, kind="generated" if isinstance(sample, int)
               else "negative" if sample == "blocked" else sample,
               setup_us=record.get("setup_us", ""), generation_us=record.get("generation_us", ""),
               bake_us=record.get("bake_and_check_us", ""), replay="", content_sha256=digest,
               **record.get("metrics", {}), admission="rejected" if error else "admitted",
               reference="", encounter="not admitted" if error else "skipped", reason=error)
    if opts.replay and row["kind"] == "generated":
        _, error2, digest2 = build(opts.kit, source, root/"replay", sample)
        if (error2, digest2) != (error, digest):
            raise AssertionError((form, sample, "inconsistent bake"))
        row["replay"] = "identical"
    if sample == "blocked":
        if "key strikes gate at tick" not in error and "Cargo key strikes Port" not in error:
            raise AssertionError((form, "expected the oversize load to fail", error))
        row["reference"] = "112.5 cm exceeds 106.25 cm"
    elif error:
        row["reference"] = "no emitted geometry"
    elif sample != "control":
        data = json.loads((directory/"surfaces.json").read_bytes())
        part = "Mantle" if form == "crawler" else "wing"
        face = data["parts"][part]
        source_face = json.loads(source.read_bytes())["parts"][part]
        if face["stencil"] != source_face["stencil"]:
            raise AssertionError("Protected ink changed")
        row.update(span=face["span"], height=face["height"],
                   bends=sum(l.get("bend", {}).get("offset", 0) != 0 for l in face["layers"]))
        try:
            checked = check(directory)
            row.update(reference="clear", audit=json.dumps(checked, sort_keys=True))
        except ValueError as fail:
            row.update(reference=str(fail))
    if not error:
        test = "Marsh crossing" if form == "crawler" else "Key delivery"
        row.update(play(opts.player, directory, test))
    yield row
    if sample == "authored" and form != "crawler" and not error:
        for action in NEGATIVES:
            yield dict(form=form, sample=action, kind="negative", admission="admitted",
                       reference="safe cancellation required", **play(opts.player, directory, action))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("kit", type=Path)
    parser.add_argument("player", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--replay", action="store_true")
    parser.add_argument("--control-only", action="store_true")
    parser.add_argument("--form", action="append", choices=FORMS)
    args = parser.parse_args()
    total = failed = 0
    with args.output.open("x", newline="") as dest:
        fields = ("form sample kind setup_us generation_us bake_us admission reference encounter "
                  "ticks native_ms reason replay content_sha256 span height bends slots file_bytes "
                  "primitives vertices triangles texture_bytes filled_cells audit")
        out = csv.DictWriter(dest, fieldnames=fields.split(), lineterminator="\n")
        out.writeheader()
        for form in FORMS:
            if args.form and form not in args.form:
                continue
            samples = ["control", "authored"]
            if form != "crawler":
                samples += ["blocked"]
            if not args.control_only:
                samples += SEEDS
            for sample in samples:
                with TemporaryDirectory(dir=args.output.parent) as root:
                    for row in run(args, form, sample, Path(root)):
                        out.writerow(row)
                        dest.flush()
                        total += 1
                        print(total, form, row["sample"], row["encounter"], row["reference"],
                              row.get("reason", ""), flush=True)
                        failed += int(row["encounter"] in ("failed", "skipped")
                                      or (row["kind"] in ("authored","control")
                                          and row["admission"] != "admitted")
                                      or (row["kind"] in ("authored","generated")
                                          and row["admission"] == "admitted"
                                          and row["reference"] != "clear"))
    if failed:
        raise SystemExit(f"{failed} failures: inspect the CSV")


if __name__ == "__main__":
    main()

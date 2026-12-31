#!/usr/bin/env python3
"""Capture matched neutral and habitat views with the real player, one private display at a time."""
import argparse
import csv
from hashlib import sha256
import json
from pathlib import Path
import subprocess as sp
import sys
from tempfile import TemporaryDirectory

from creature_evidence import binary

HERE = Path(__file__).resolve().parent
BOOKS = HERE.parents[1] / "blockloom-core/examples/creature_kit/books"
FORMS = ["keywing-smooth", "keywing-grid", "keywing-paper", "crawler"]
SETS = ["stills", "motion", "seeds", "distance", "timing"]


def views(form, options):
    if "stills" in options.sets:
        yield "still", "control", "still", 3
        for camera in ["still", "portrait", "ink"]:
            yield camera, "", "still", 3
        if form != "crawler":
            yield "signal", "", "still", 3
    if "seeds" in options.sets:
        for seed in options.seeds:
            yield "still", str(seed), "still", 3
    if "motion" in options.sets:
        length = 12 if form == "crawler" else 9
        for source in ("control", ""):
            yield "play", source, "movie", length
        if form != "keywing-paper":
            yield "orbit", "", "movie", 10
    if "distance" in options.sets:
        yield "far", "", "movie", 12 if form == "crawler" else 9
        if form != "keywing-paper":
            yield "lod", "", "movie", 13


def capture(path, metadata, pack, mode, duration, args):
    path.mkdir(exist_ok=False, parents=True)
    (path / "build.json").write_text(json.dumps(metadata, indent=2))
    with (path / "capture.log").open("w") as log:
        sp.run([sys.executable, "-B", HERE / "creature_shot.py", args.player, "--pack", pack,
                "--mode", mode, "--seconds", str(duration), "--out", path],
               stdout=log, stderr=sp.STDOUT, check=True, timeout=100)
    if (path / "binary.json").read_bytes() != args.identity:
        raise RuntimeError("Player changed during capture. Rerun with a stable build.")
    bad = [line for line in (path / "editor.log").read_text(errors="replace").splitlines()
           if "Failed to load" in line or "Validation Error" in line]
    if bad:
        raise RuntimeError(str(bad[:2]))


def build(args, form, camera, source, folder):
    cmd = [args.kit, "wildlife", BOOKS / (form + ".json"), folder, camera]
    if source:
        cmd.append(source)
    proc = sp.run(cmd, text=True, capture_output=True, timeout=140)
    if proc.returncode:
        raise RuntimeError(proc.stderr.strip())
    data = {"form": form, "view": camera, "sample": source or "authored"}
    for line in proc.stdout.splitlines():
        if line.startswith("{"):
            data.update(json.loads(line))
    return data


def timing(args, form, dest):
    with TemporaryDirectory(dir=args.out) as scratch:
        packs = {}
        for source in ("control", ""):
            folder = Path(scratch) / (source or "authored")
            meta = build(args, form, "play", source, folder)
            packs[source] = (meta, folder / "game.pack")
        for i in range(args.repeat):
            for source in (["", "control"] if i % 2 else ["control", ""]):
                root = args.out / form / f"timing-{source or 'authored'}-{i}"
                print(root, flush=True)
                if args.resume and (root/"binary.json").is_file():
                    assert (root/"binary.json").read_bytes() == args.identity
                else:
                    capture(root, *packs[source], "timing", 5, args)
                profile = json.loads((root / "profile.json").read_bytes())
                assert profile["resolution"] == [960, 720]
                row = [form, source or "authored", i, profile["frames"], profile["adapter"]["name"],
                       profile["adapter"]["backend"], profile["msaa"]]
                for field in ["frame_ms", "fixed_ms", "main_ms", "gpu_ms"]:
                    row.extend(round(profile[field][stat], 4) for stat in ("mean", "p95"))
                row.append(profile["gpu_peak_bytes"]["allocated"])
                dest.writerow(row)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("kit", type=Path)
    p.add_argument("player", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--sets", choices=SETS, nargs="+", default=SETS)
    p.add_argument("--resume", action="store_true")
    p.add_argument("--forms", choices=FORMS, nargs="+", default=FORMS)
    p.add_argument("--seeds", type=int, nargs="+", default=[1, 5, 25])
    p.add_argument("--repeat", type=int, default=3)
    args = p.parse_args()
    args.player = args.player.resolve(strict=True)
    args.kit = args.kit.resolve(strict=True)
    args.identity = json.dumps(binary(args.player), indent=2).encode()
    args.out.mkdir(exist_ok=True, parents=True)
    signature = json.dumps({"player": binary(args.player), "kit": binary(args.kit),
                           "books": {p.name: sha256(p.read_bytes()).hexdigest()
                                     for p in sorted(BOOKS.glob("*.json"))}}, indent=2)
    manifest = args.out / "inputs.json"
    if manifest.exists():
        if manifest.read_text() != signature:
            raise RuntimeError("Inputs changed. Use another output folder.")
    else:
        manifest.write_text(signature)
    for form in args.forms:
        for camera, source, mode, duration in views(form, args):
            root = args.out / form / (f"{camera}-{source}" if source else camera)
            if args.resume and (root / "binary.json").is_file():
                assert (root / "binary.json").read_bytes() == args.identity
                assert (root / "image.png").is_file()
                if mode == "movie":
                    assert (root / "capture.mp4").is_file()
                continue
            print(root, flush=True)
            with TemporaryDirectory(dir=args.out) as scratch:
                stage = Path(scratch) / "pack"
                meta = build(args, form, camera, source, stage)
                capture(root, meta, stage / "game.pack", mode, duration, args)
    if "timing" in args.sets:
        with (args.out / "timing.csv").open("w" if args.resume else "x", newline="") as out:
            writer = csv.writer(out, lineterminator="\n")
            writer.writerow(("form sample run frames adapter backend msaa frame_ms frame_p95 "
                             "fixed_ms fixed_p95 main_ms main_p95 gpu_ms gpu_p95 allocated").split())
            for form in args.forms:
                timing(args, form, writer)
                out.flush()


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Export and measure a changing section in the stock desktop profiler."""

from pathlib import Path
from tempfile import TemporaryDirectory
import argparse
import json
import os
import subprocess

from build import ID, blank, editor

# Hold density, camera, light and tick rate fixed across the workload.
SCRIPT = """
use blockloom::*;
const PLUGIN:&str="com.blockworked.fourspace";
fn start(me:&Actor) {
    me.set_data("step",1.);
}
fn tick(me:&Actor, _:f32) {
    let offset=me.plugin_number(PLUGIN,"slice",&[]).unwrap();
    if offset.abs()>=12. {me.set_data("step",-offset.signum());}
    let value=offset+me.data("step");
    me.plugin_call(PLUGIN,"view",&[value.into(),HINTS.into()]);
}
blockloom::export!(start=start,tick=tick);
"""


def workload(sh, base, kind, n):
    folder, actor = blank(sh, base, "Bench", camera=(0, 0, 6.8))
    cols = min(n, 16)
    rows = (n + cols - 1) // cols
    for i in range(n):
        object_id = f"Cell{i}"
        fields = dict(
            id=object_id,
            x=(i % cols - (cols - 1) / 2) * 52,
            y=(i // cols - (rows - 1) / 2) * 52,
            z=0,
            w=i * 80 if kind in ("sparse", "hints") else 0,
            parent="",
            role="Fixed",
            color="#57B5AC",
        )
        if kind == "ball":
            sh(ID + "/ball", radius=15, **fields)
        else:
            sh(ID + "/box4", hx=15, hy=15, hz=15, hw=15, **fields)
        if kind in ("oblique", "hints"):
            for plane, angle, second, degrees in [("YW", 30, "XZ", 10), ("XW", 35, "YZ", 20)]:
                sh(
                    ID + "/turn",
                    object=object_id,
                    frame="World",
                    plane=plane,
                    angle=angle,
                    second=second,
                    degrees=degrees,
                )
    sh("create-script", actorId=actor)
    sh("save-project")
    sh("close-project")
    (script,) = (folder / "assets/scripts").glob("*.rs")
    script.write_text(SCRIPT.replace("HINTS", str(kind == "hints").lower()))
    return folder


def measure(args, kind, n):
    out = args.out.resolve() / f"{kind}-{n}"
    with TemporaryDirectory(prefix="slice-bench-") as folder:
        base = Path(folder)
        os.environ["BLOCKLOOM_DATA_DIR"] = str(base / "data")
        with editor() as sh:
            project = workload(sh, base, kind, n)
        with editor() as sh:
            sh("open-project", path=str(project))
            assert len(sh(ID + "/inspect")["objects"]) == n
            game = sh("build-game", path=str(base / "desktop"), fast=False)
            assert game["scripts"] == 1
        summary = out.with_suffix(".json")
        env = dict(
            os.environ,
            BLOCKLOOM_PROFILE_OUT=str(summary),
            BLOCKLOOM_PROFILE_SECONDS=str(args.seconds),
            BLOCKLOOM_PROFILE_WARMUP=str(args.warmup),
            BLOCKLOOM_PROFILE_VSYNC="0",
        )
        if args.trace:
            env["BLOCKLOOM_PROFILE_MESHES"] = str(out.with_suffix(".jsonl"))
        with out.with_suffix(".log").open("wb") as log:
            subprocess.run(
                [game["binary"]],
                cwd=game["dir"],
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
                timeout=120,
                check=True,
            )
        report = json.loads(summary.read_text())
        assert report["frames"] > 0
        print(kind, n, "frames", report["frames"], "p95 ms", report["frame_ms"]["p95"], flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--seconds", type=float, default=5)
    p.add_argument("--warmup", type=float, default=3)
    p.add_argument("--trace", action="store_true")
    kinds = ["box", "oblique", "ball", "sparse", "hints"]
    p.add_argument("--kinds", nargs="+", choices=kinds, default=kinds)
    p.add_argument("--counts", nargs="+", type=int, choices=range(1, 129), default=[1, 8, 32, 128])
    args = p.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    for kind in args.kinds:
        for n in args.counts:
            measure(args, kind, n)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Streamed detail against whole models on this machine's graphics card.

Makes the Weathered coast sample, bakes it, and plays one camera track three
ways with no window: whole, with ordinary levels of detail, and streamed. Then
it measures how far apart the pictures are, looks for holes, edits a section
midway, runs out of memory on purpose, and plays an exported copy from
elsewhere. Use a release build:

    just build && python3 scripts/detail-trial.py

Everything lands in target/detail-trial/: pictures in a folder a run, every
frame's numbers in frames.jsonl beside them, and a table in results.json.
A player built with --features meshlet-trial also tries the engine's meshlets.
"""

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from corpus import open_entry  # noqa: E402
from perf import release_shell  # noqa: E402
from smoke import Failed, Shell  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
CLIFF = "assets/coast/cliff.glb"


def step(name, at, look, seconds=0, **more):
    return {"name": name, "at": at, "look": look, "seconds": seconds, **more}


ARM = ([8.9, 20.2, -9.3], [9.5, 20.1, -11])
TIMBER = ([-9.5, 19.35, -9.3], [-10.6, 18.8, -9.6])
RAIL = ([0.4, 20.1, -3.0], [1.6, 19.2, -1.0])
OVERLOOK = ([40, 33, 40], [0, 12, -2])
AWAY = ([40, 33, 40], [60, 20, 60])
FACE = ([6, 7, 13.5], [2, 8.5, 2])
VESSEL = ([33, 4, 33], [26, 1.6, 24])

# From arm's length to the overlook, a fast turn and back, and two jumps.
WALK = [
    step("arm", *ARM, picture=True),
    step("timber", *TIMBER, 3, picture=True),
    step("rail", *RAIL, 3, picture=True),
    step("overlook", *OVERLOOK, 5, picture=True),
    step("turn", *AWAY, 0.4),
    step("turned", *OVERLOOK, 0.4, picture=True),
    step("back", *ARM, picture=True, sudden=True),
    step("face", *FACE, picture=True, sudden=True),
    step("vessel", *VESSEL, 3, picture=True),
]
VIEWS = [
    step("arm", *ARM, picture=True),
    step("timber", *TIMBER, picture=True),
    step("rail", *RAIL, picture=True),
    step("overlook", *OVERLOOK, picture=True),
    step("face", *FACE, picture=True),
    step("vessel", *VESSEL, picture=True),
]
EDIT = [
    step("before", *FACE, picture=True),
    step("edited", *FACE, bake="rebaked", picture=True, sudden=True),
    step("after", [9, 7, 12], [2, 8.5, 2], 1, picture=True),
]


class Trial:
    def __init__(self, player, out, size, env):
        self.player, self.out, self.size, self.env = player, out, size, env
        self.rows, self.bad = {}, []

    def play(self, name, game, way, steps, **track):
        track = {"size": self.size, "fps": 60, **track, "steps": steps}
        folder = self.out / name
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        written = self.out / f"{name}.json"
        written.write_text(json.dumps(track, indent=1))
        print(f"{name} ...", flush=True)
        self.call([game, written, folder, way], self.out / f"{name}.log")
        told = json.loads((folder / "summary.json").read_text())
        self.rows[name] = told
        if told["audit"]:
            self.bad.append(f"{name}: {told['audit']}")
        return told

    def call(self, args, log):
        with open(log, "w") as to:
            code = subprocess.run([str(self.player), "--try-detail", *map(str, args)],
                                  env=self.env, stdout=to, stderr=subprocess.STDOUT).returncode
        if code:
            raise Failed(f"The player stopped with {code}: read {log}")
        return log.read_text(errors="replace")

    def compare(self, a, b):
        out = self.out / f"{a} against {b}"
        said = self.call(["compare", self.out / a, self.out / b, out], self.out / f"{b} apart.log")
        lines = [line for line in said.splitlines() if " rms, " in line]
        print(f"{b} against {a}:", *lines, sep="\n  ")
        return lines


def table(rows):
    mib = 2**20
    print(f"\n{'run':<20}{'frames':>7}{'median':>8}{'p95':>8}{'worst':>8}{'GPU':>7}{'GPU p95':>9}"
          f"{'triangles':>11}{'meshes':>9}{'choosing':>10}{'pages in':>10}{'sent':>9}")
    for name, r in rows.items():
        gpu = [f"{r[k]:.2f}" if r[k] is not None else "?" for k in ("gpuMedian", "gpuP95")]
        print(f"{name:<20}{r['frames']:>7}{r['median']:>8.2f}{r['p95']:>8.2f}{r['worst']:>8.1f}"
              f"{gpu[0]:>7}{gpu[1]:>9}{r['meanTriangles']:>11,}{r['mostMeshBytes'] / mib:>6.0f} MB"
              f"{r['choosingMedian']:>10.3f}{r['totals']['pages_in']:>10}{r['totals']['sent'] / mib:>6.0f} MB")
    print("Times in milliseconds.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--size", default="1920x1080")
    parser.add_argument("--gpu-mb", type=float, default=48, help="the small budget for models, in MiB")
    parser.add_argument("--film", action="store_true", help="also keep every second frame of the walk, both ways")
    parser.add_argument("--project", type=pathlib.Path, help="use this baked Weathered coast project")
    parser.add_argument("--player", type=pathlib.Path, help="use this blockloom-runtime")
    parser.add_argument("--shell", type=pathlib.Path, help="use this blockloom-shell")
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "target" / "detail-trial")
    parser.add_argument("--adapter", help="graphics card to use, by part of its name")
    parser.add_argument("--only", nargs="*", help="walk, views, holes, tiny, edit, export or meshlets")
    args = parser.parse_args()

    exe, build = (args.shell, "given") if args.shell else release_shell()
    if exe is None:
        sys.exit("No blockloom-shell: run `just build` first, or pass --shell.")
    if build == "debug":
        print("Only a debug build was found: times will say little about a game")
    player = args.player or exe.with_name(exe.name.replace("shell", "runtime"))
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env.setdefault("BLOCKLOOM_DATA_DIR", str(out / "data"))
    if args.adapter:
        env["WGPU_ADAPTER_NAME"] = args.adapter
    trial = Trial(player.resolve(), out, [int(n) for n in args.size.lower().split("x")], env)
    card = trial.call(["card"], out / "card.log")
    card = json.loads(card[card.index("{\n"):card.rindex("}") + 1])
    print(json.dumps(card, indent=1))
    wanted = lambda what: not args.only or what in args.only  # noqa: E731

    shell = Shell(exe, False, env)
    work = pathlib.Path(tempfile.mkdtemp(prefix="blockloom-detail-"))
    try:
        if args.project:
            project = args.project.resolve()
            shell.run(f'open-project path="{project}" other_editor=true')
        else:
            print("Making and baking the sample ...", flush=True)
            open_entry(shell, work, "coast", "sample", ("weathered-coast", "ThreeD"))
            project = next(p for p in work.iterdir() if (p / "assets.index").is_file())
            shell.run("bake-dense wait=true")
        small = {"gpuMb": args.gpu_mb, "cpuMb": 32}
        if wanted("walk"):
            trial.play("walk stock", project, "stock", WALK)
            trial.play("walk lods", project, "lods", WALK)
            trial.play("walk streamed", project, "streamed", WALK, **small)
            trial.play("walk roomy", project, "streamed", WALK, gpuMb=256, cpuMb=96)
            if args.film:
                trial.play("film stock", project, "stock", WALK, film=2)
                trial.play("film streamed", project, "streamed", WALK, film=2, **small)
        if wanted("views"):
            trial.play("views stock", project, "stock", VIEWS, still=True)
            trial.play("views lods", project, "lods", VIEWS, still=True)
            trial.play("views streamed", project, "streamed", VIEWS, still=True, **small)
            trial.play("views roomy", project, "streamed", VIEWS, still=True, gpuMb=256, cpuMb=96)
            for other in ("lods", "streamed", "roomy"):
                trial.compare("views stock", f"views {other}")
        if wanted("holes"):
            trial.play("holes stock", project, "stock", VIEWS, cover=True)
            trial.play("holes streamed", project, "streamed", VIEWS, cover=True, gpuMb=256, cpuMb=96)
            trial.compare("holes stock", "holes streamed")
        if wanted("tiny"):
            trial.play("tiny", project, "streamed", WALK, gpuMb=8, cpuMb=8, slowReads=60, brokenPages=11,
                       wait=120)
        if wanted("edit"):
            copy = work / "edited coast"
            shutil.copytree(project, copy)
            shell.run(f'open-project path="{copy}" other_editor=true')
            shell.run(f"edit-dense path={CLIFF} at=[-2,8.5,-5.5] radius=3.4 push=[0,0,-1.6] wait=true")
            baked = work / "playing coast"
            shutil.copytree(project, baked)
            shutil.copytree(copy / ".blockloom" / "geometry", baked / "rebaked")
            shutil.copy(copy / "assets.index", baked / "rebaked" / "assets.index")
            trial.play("edit", baked, "streamed", EDIT, still=True)
            shell.run(f'open-project path="{project}" other_editor=true')
        if wanted("export"):
            shell.run(f'build-game path="{work / "build"}" fast=false')
            built = next(p for p in (work / "build").iterdir() if p.is_dir())
            models = [p.name for p in built.rglob("*.glb") if p.stat().st_size > 2**22]
            if models:
                trial.bad.append(f"The export carries whole models: {models}")
            moved = work / "elsewhere"
            shutil.move(built, moved)
            own = next(p for p in moved.iterdir() if p.is_file() and os.access(p, os.X_OK)
                       and p.suffix in ("", ".exe"))
            trial.player = own
            trial.play("exported", moved, "streamed", WALK, **small)
            trial.play("exported again", moved, "streamed", WALK, **small)
            trial.player = player.resolve()
        if wanted("meshlets") and card["meshletsBuiltIn"]:
            if card["meshlets"]:
                trial.play("meshlets", project, "meshlets", VIEWS, still=True)
            else:
                print(f"No meshlets: this card lacks {card['meshletsLack']}")
    finally:
        shell.close()
        shutil.rmtree(work, ignore_errors=True)
    (out / "results.json").write_text(json.dumps({"card": card, "build": build, "runs": trial.rows}, indent=1))
    table(trial.rows)
    print(f"Pictures and every frame's numbers are in {out}")
    if trial.bad:
        sys.exit("\n".join(["These went wrong:", *trial.bad]))


if __name__ == "__main__":
    try:
        main()
    except Failed as why:
        sys.exit(str(why))

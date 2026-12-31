#!/usr/bin/env python3
"""Reimport, build, play a shipped pack and cold-boot the actual Linux executable."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess as sp
import sys
from tempfile import TemporaryDirectory
from creature_evidence import binary, snapshot


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("kit", type=Path)
    p.add_argument("player", type=Path)
    p.add_argument("project", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--bellroot", action="store_true")
    args = p.parse_args()
    out = args.out.resolve()
    out.mkdir(exist_ok=False, parents=True)
    here = Path(__file__).resolve().parent
    kit, player = args.kit.resolve(strict=True), args.player.resolve(strict=True)
    details = {"kit": binary(kit), "player": binary(player)}

    with TemporaryDirectory(dir=out) as scratch:
        work = Path(scratch)
        src = work / "copy"
        snapshot(args.project, src)
        private = dict(os.environ, BLOCKLOOM_DATA_DIR=str(work / "data"))

        def run(*cmd, log):
            result = sp.run(cmd, capture_output=True, text=True, cwd=work, env=private, timeout=150)
            (out / (log + ".log")).write_text(result.stdout + result.stderr)
            if result.returncode:
                raise RuntimeError(f"See {log}.log: {result.stderr[-380:]}")
            return result.stdout

        draft = work / "reimport"
        run(kit, "reimport", src, draft, log="reimport")
        for name in ["rig.json", "recipe.json", "surfaces.json", "looks.json"]:
            if (src / name).is_file():
                assert (src / name).read_bytes() == (draft / name).read_bytes(), name
        log = run(kit, "export", src, player, work / "linux", log="export")
        exe = Path(log.strip().split("Launch ")[-1])
        assert exe.is_file() and exe.is_relative_to(work / "linux")
        game = exe.parent / "game"
        details["launcher"] = binary(exe)
        details["executable"] = binary(exe.parent / ".blockloom-player")
        assert details["executable"]["sha256"] == details["player"]["sha256"]
        details["assets"] = {}
        for file in sorted((src / "assets/creatures").rglob("*")):
            if file.is_file():
                key = file.relative_to(src)
                data = file.read_bytes()
                for tree in (draft, game):
                    assert (tree / key).read_bytes() == data, key
                details["assets"][str(key)] = sha256(data).hexdigest()
        details["indexes"] = [str(f.relative_to(game)) for f in game.rglob("index.json")]
        if any(n.endswith(".glb") for n in details["assets"]):
            assert details["indexes"], "Missing cooked mesh lookup"
        details["game_bytes"] = sum(f.stat().st_size for f in game.rglob("*") if f.is_file())

        def traversal(executable, root, label):
            report = run(executable, "--test", root / "game.pack", "--project-dir", root,
                         "--ticks", "1000", log=label)
            result = [json.loads(s) for s in report.splitlines() if s.startswith("{")]
            assert result and all(v["passed"] and v["ticks"] > 0 for v in result), result
            return sorted((v["name"], v["ticks"]) for v in result)

        details["reimport"] = traversal(player, draft, "reimport-tests")
        details["shipped"] = traversal(exe, game, "shipped-tests")
        assert details["shipped"] == details["reimport"]
        driver = "creature_export.py" if args.bellroot else "creature_shot.py"
        flags = [] if args.bellroot else ["--mode", "movie", "--seconds", "12"]
        run(sys.executable, "-B", here / driver, exe, "--out", out / "cold", *flags, log="cold")
        logs = list((out / "cold").glob("*.log"))
        for log in logs:
            errors = [s for s in log.read_text(errors="replace").splitlines()
                      if "Failed to load" in s or "Validation Error" in s]
            assert not errors, errors[:2]
        (out / "result.json").write_text(json.dumps(details, indent=2))
        print(exe, details["shipped"], len(details["assets"]), "files", flush=True)


if __name__ == "__main__":
    main()

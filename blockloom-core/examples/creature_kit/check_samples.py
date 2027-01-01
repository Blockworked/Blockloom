#!/usr/bin/env python3
"""Verify the editable Studio examples in isolation with the kit and the built player."""
import argparse
import json
import os
from pathlib import Path
import subprocess as sp
from tempfile import TemporaryDirectory
from zipfile import ZipFile


def main(opts):
    kit = opts.kit.resolve(strict=True)
    player = opts.player.resolve(strict=True)
    with TemporaryDirectory() as temp:
        env = dict(os.environ, BLOCKLOOM_DATA_DIR=temp)
        root = Path(temp)
        with ZipFile(opts.archive) as archive:
            if any(".blockloom" in Path(name).parts for name in archive.namelist()):
                raise ValueError("Local state in samples: exclude locks, caches and session files")
            archive.extractall(root)
        projects = sorted((root / "Studio projects").glob("*/project.blockloom"))
        if not projects:
            raise ValueError("No projects in bundle: check the archive root")
        seen = set()
        for n, entry in enumerate(projects):
            folder = entry.parent
            key = json.loads(entry.read_bytes())["id"]
            assert key not in seen
            seen.add(key)
            trial = root / f"case{n}"
            sp.run([kit, "reimport", folder, trial], check=True, env=env,
                   stdout=sp.DEVNULL, timeout=150)
            for file in ["recipe.json", "rig.json", "surfaces.json", "looks.json"]:
                if (folder / file).is_file():
                    assert (folder / file).read_bytes() == (trial / file).read_bytes(), file
            for asset in (folder/"assets/creatures").glob("**/*"):
                if asset.is_file():
                    assert asset.read_bytes() == (trial / asset.relative_to(folder)).read_bytes()
            run = sp.run([player, "--test", trial / "game.pack", "--project-dir", trial,
                          "--ticks", "1000"], check=True, env=env, stdout=sp.PIPE,
                         timeout=150, text=True)
            tests = [json.loads(s) for s in run.stdout.splitlines() if s.startswith("{")]
            if not tests or not all(t["passed"] and t["ticks"] > 0 for t in tests):
                raise ValueError(f"{folder.name}: inspect native tests {tests}")
            print(folder.name, {t["name"]: t["ticks"] for t in tests}, flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("kit", type=Path)
    p.add_argument("player", type=Path)
    p.add_argument("--archive", type=Path, default=Path(__file__).with_name("Studio projects.zip"))
    main(p.parse_args())

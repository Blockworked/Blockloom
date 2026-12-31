#!/usr/bin/env python3
"""Prepare a disposable copy from an existing local 515 Git object. Leave both repos alone."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tarfile

REVISION = "21e74c0489ae349b865fbc575c2499c6dfd17c34"


def stage(source, stage_dir):
    here = Path(__file__).resolve().parent
    deps = here.parents[3] / ".patched-deps"
    if not deps.is_dir():
        raise SystemExit("Missing dependencies: run just prepare-patched-deps in the kit tree")
    stage_dir.mkdir(parents=True, exist_ok=False)
    with subprocess.Popen(["git", "-C", source, "archive", REVISION], stdout=subprocess.PIPE) as proc:
        with tarfile.open(mode="r|", fileobj=proc.stdout) as archive:
            archive.extractall(stage_dir, filter="data")
        if proc.wait():
            raise SystemExit("Source unavailable: use a checkout with the pinned 515 revision")
    (stage_dir / ".patched-deps").symlink_to(deps, target_is_directory=True)
    tests = stage_dir / "blockloom-runtime/src/living/bodies"
    shutil.copy2(here / "consumer_515.rs", tests)
    with (tests / "tests.rs").open("a", encoding="utf-8") as module:
        module.write('\ninclude!("consumer_515.rs");\n')
    shutil.copy2(here / "view_515.rs", stage_dir / "blockloom-core/examples")
    print(f"Staged {REVISION} with one consumer test and one presentation example in {stage_dir}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("repo", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    stage(args.repo, args.destination)

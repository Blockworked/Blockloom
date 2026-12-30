#!/usr/bin/env python3
"""Play a two-client match locally. Close either window to save and exit."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default = Path(__file__).resolve().parents[1] / "target/debug/blockloom-runtime"
    parser.add_argument("--runtime", type=Path, default=default)
    parser.add_argument("--directory", type=Path, help="keep or resume a match in this folder")
    parser.add_argument("--project", type=Path, help="use a saved arena instead of the demo project")
    parser.add_argument("--confirmed", action="store_true", help="new projects wait for receipts")
    layout = parser.add_mutually_exclusive_group()
    layout.add_argument("--cooperative", action="store_true", help="start a new cooperative relay")
    layout.add_argument("--sluice", action="store_true", help="relay with a finite water gate")
    args = parser.parse_args()
    runtime = args.runtime.resolve()
    if not runtime.is_file():
        parser.error("Missing runtime: build blockloom-runtime or pass --runtime PATH")
    root = args.directory or Path(tempfile.mkdtemp(prefix="star-ferry-"))
    root = root.resolve()
    root.mkdir(exist_ok=True, mode=0o700)
    project = args.project or root / "arena"
    session = root / "session"
    if args.project or project.exists():
        if args.confirmed or args.cooperative or args.sluice:
            parser.error("Existing arena: omit the new project options or use a new directory")
    else:
        profile = "confirmed" if args.confirmed else "rollback"
        opts = ["cooperative"] if args.cooperative else []
        if args.sluice:
            opts = ["sluice"]
        subprocess.run([runtime, "--cohort-create", project, profile, *opts], check=True)

    print(f"Project {project}\nSave {session}", flush=True)
    print("Focus either window. P1 uses WASD and Space. P2 uses arrows and Enter.", flush=True)
    os.execv(runtime, [runtime, "--cohort-local", project, session])


if __name__ == "__main__":
    main()

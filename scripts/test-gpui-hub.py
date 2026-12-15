#!/usr/bin/env python3
"""Exercise the shipped Hub's display-free interface against a private project list."""
import json
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    binary = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release" / (
        "blockloom-hub.exe" if os.name == "nt" else "blockloom-hub")
    with tempfile.TemporaryDirectory(prefix="blockloom-hub-") as temporary:
        root = Path(temporary)
        env = dict(os.environ, BLOCKLOOM_HUB_DIR=str(root / "hub"),
                   BLOCKLOOM_DATA_DIR=str(root / "data"))
        project = root / "Sample project"
        project.mkdir()
        (project / "project.blockloom").write_text(
            json.dumps({"name": "Sample", "world": {"mode": "TwoD"}}), encoding="utf-8")

        def run(*args):
            output = subprocess.check_output([binary.resolve(), "--hubctl", *args],
                                             env=env, timeout=20)
            return json.loads(output)

        run("remember", project)
        rows = run("projects")
        if len(rows) != 1 or rows[0]["name"] != "Sample" or not rows[0]["available"]:
            raise RuntimeError(f"Hub did not remember the test project: {rows}")
        run("forget", project)
        if run("projects") or not (project / "project.blockloom").is_file():
            raise RuntimeError("Removing the list entry must preserve the project folder")


if __name__ == "__main__":
    main()

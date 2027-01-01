#!/usr/bin/env python3
"""Verify the linked player and break one dependency at a time on private copies."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from stock_project import command


CASES = {
    "control": "",
    "missing gate": "The dry gate is missing",
    "occupied destination": "The receiving cell is full",
    "blocked soil": "The excavated soil has nowhere to go",
    "wrong soil ID": "The channel has no accepted site",
    "wrong gate ID": "The bank has no accepted site",
    "blocked valve": "No water reached the second vessel",
    "removed lintel": "Missing lintel load",
    "sealed pores": "The bank stayed dry",
    "high wet threshold": "The bank stayed dry",
    "strong bank": "Gate unavailable",
    "closed spillway": "The new spillway stayed dry",
    "heater disconnected": "The bank missed the phase change",
    "long plateau": "The bank stayed cold",
    "missing inlet": "Carried cell has no inlet: add a pump and a valve",
    "wrong pump condition": "The loaded end stayed level",
    "light ballast": "The loaded end stayed level",
    "extra support": "The loaded end stayed level",
    "premature pump": "The pump moved water through a closed gate",
    "wrong pump source": "The ballast pump drew from the wrong vessel",
    "extra stock": "Water inventory changed before play",
}


def change(project, case):
    field = project["living"]["materials"]
    cells = {cell["id"]: cell for cell in field["cells"]}
    links = {link["valve"]: link for link in field["links"]}
    world = next(r["payload"] for r in project["plugin_resources"]
                 if r["plugin"] == "com.blockworked.voxel" and r["type_id"] == "world")
    edits = world["edits"]
    if case == "control":
        return
    if case == "missing gate":
        edits.remove("set -1 1 6 dirt")
    elif case == "occupied destination":
        edits.append("set 0 1 6 stone")
    elif case == "blocked soil":
        edits.append("set -4 1 9 stone")
    elif case == "wrong soil ID":
        field["sites"][1]["after"] = 2
    elif case == "wrong gate ID":
        field["sites"][0]["after"] = 2
    elif case == "blocked valve":
        links["valve"]["rate"] = 0
    elif case == "removed lintel":
        cells["lintel"]["load"] = 0
    elif case == "sealed pores":
        links["cut"]["rate"] = 0
    elif case == "high wet threshold":
        cells["bank"]["wet_at"] = 1800
    elif case == "strong bank":
        cells["bank"]["strength"] = 10000
    elif case == "closed spillway":
        links["spill"]["rate"] = 0
    elif case == "heater disconnected":
        cells["bank"]["heater"] = ""
    elif case == "long plateau":
        cells["bank"]["latent"] = 3000
    elif case == "missing inlet":
        links["ballast"]["rate"] = 0
    elif case == "wrong pump condition":
        links["ballast"]["when"] = "cold"
    elif case == "light ballast":
        links["ballast"]["rate"] = 1
    elif case == "extra support":
        edits.append("fill 7 1 14 8 4 15 stone")
    elif case == "premature pump":
        project["living"]["regions"][0]["fields"]["ballast"] = 1
        links["ballast"]["watch"] = ""
    elif case == "wrong pump source":
        links["ballast"]["from"] = 0
    elif case == "extra stock":
        cells["right"]["water"] = 500
    else:
        raise ValueError(case)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--runtime", type=Path)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    parser.add_argument("--case", action="append", choices=CASES)
    args = parser.parse_args()
    root = args.project.resolve()
    runtime = args.runtime or root / ".blockloom/runtime/bin/blockloom-runtime"
    failed = []
    for case in args.case or CASES:
        with tempfile.TemporaryDirectory(prefix="material-lock-") as temp:
            folder = Path(temp) / "Lock"
            shutil.copytree(root, folder, ignore=shutil.ignore_patterns(".blockloom", "target"))
            env = dict(os.environ, BLOCKLOOM_DATA_DIR=str(Path(temp) / "data"))
            with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True, env=env) as shell:
                command(shell, "open-project", path=str(folder))
                command(shell, "plugin-sync", offline=True)
                command(shell, "close-project")
            path = folder / "project.blockloom"
            project = json.loads(path.read_bytes())
            change(project, case)
            path.write_text(json.dumps(project), encoding="utf-8")
            process = subprocess.run(
                [runtime.resolve(), "--test", folder, "--name", "Open the lock and load the beam"],
                env=env,
                capture_output=True, text=True, timeout=90,
            )
            rows = [json.loads(s) for s in process.stdout.splitlines() if s.startswith('{"name"')]
            if len(rows) != 1:
                raise RuntimeError(f"{case}: check the linked player\n{process.stdout}\n{process.stderr[-1500:]}")
            result, = rows
            expected = CASES[case]
            print(json.dumps({"case": case, **result}), flush=True)
            if ((process.returncode == 0) != (not expected)
                    or result["passed"] != (not expected)
                    or result["reason"] != expected):
                failed.append(case)
    if failed:
        raise SystemExit(f"Unexpected results for {', '.join(failed)}: check the first failed milestone")


if __name__ == "__main__":
    main()

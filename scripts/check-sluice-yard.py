#!/usr/bin/env python3
"""Break one part of a fresh Sluice yard per run. Check the first failing milestone."""

import argparse
import contextlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

from smoke import ROOT, Shell, check


CASES = {
    "BlockedValve": "The right water column stayed low",
    "ShortLift": "The deck left the parcel behind",
    "NoDeckCollider": "The deck left the parcel behind",
    "NoSensor": "The parcel never reached the sensor",
    "RaisedPlot": "Sculpted terrain raised the survey weight",
    "OpenHole": "The survey weight lost support",
    "NoTerrainSupport": "The survey weight lost support",
    "SlowInlet": "The clay stayed dry",
    "StrongBank": "The bank kept its full strength",
    "NoSeal": "The failed bank left the channel open",
    "DelayedHeat": "The kiln stayed cold",
    "SlowReturn": "The return pump left water behind",
}


def edit(shell, folder):
    project = json.loads((folder / "project.blockloom").read_bytes())
    scene = json.loads((folder / project["scenes"][0]["path"]).read_bytes())
    actors = {a["name"]: a for a in scene["actors"]}
    case = folder.name
    if case in ("RaisedPlot", "OpenHole"):
        brush = ({"op": "Flatten", "target": {"kind": "Heights"}, "level": 0.75}
                 if case == "RaisedPlot" else {"op": "Paint", "target": {"kind": "Holes"}})
        brush.update(radius=0.4, strength=1, falloff=0)
        stroke = json.dumps({"brush": brush, "stamps": [[0, 0]]}, separators=(",", ":"))
        shell.run(f'paint-terrain actorId={actors["Survey plot"]["id"]} stroke={stroke}')
        return
    if case in ("NoDeckCollider", "NoSensor"):
        actor = actors["Lift" if case == "NoDeckCollider" else "Delivery sensor"]
        collider, = [c["collider"] for c in actor["components"] if c["component"] == "Collider"]
        shell.run(f'remove-collider colliderId={collider["id"]}')
        return

    world = project["living"]
    field = world["materials"]
    bank = next(c for c in field["cells"] if c["id"] == "bank")
    inlet = next(link for link in field["links"] if link["valve"] == "dig")
    if case == "BlockedValve":
        next(link for link in field["links"] if link["valve"] == "valve")["rate"] = 0
    elif case == "ShortLift":
        lift = next(b for b in field["bindings"] if b["actor"] == actors["Lift"]["id"])
        lift["travel_mm"][1] //= 2
    elif case == "NoTerrainSupport":
        del field["terrain_supports"]
    elif case == "SlowInlet":
        inlet["rate"] = 10
    elif case == "StrongBank":
        bank["strength"] = 3000
    elif case == "NoSeal":
        del inlet["watch"]
    elif case == "DelayedHeat":
        bank["latent"] = 3000
    elif case == "SlowReturn":
        for link in field["links"]:
            if link["valve"] == "return":
                link["rate"] = 1
    else:
        raise ValueError(case)
    shell.run("set-living-world world=" + json.dumps(world, separators=(",", ":")))


def failure(binaries, folder, env):
    result = subprocess.run(
        [binaries / "blockloom-runtime", "--test", folder],
        env=env, capture_output=True, text=True, timeout=120,
    )
    check(result.returncode == 1, f"{folder.name}: inspect {result.stdout} {result.stderr}")
    return json.loads(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/debug")
    binaries = parser.parse_args().bin_dir.resolve()
    with tempfile.TemporaryDirectory(prefix="sluice-") as data:
        env = dict(os.environ, BLOCKLOOM_DATA_DIR=data)
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        projects = Path(data) / "Projects"
        projects.mkdir()
        with contextlib.closing(Shell(binaries / "blockloom-shell", False, env)) as shell:
            for case, reason in CASES.items():
                folder = projects / case
                shell.run(f'create-project name={case} location="{projects}" mode=ThreeD sample=sluice-yard')
                edit(shell, folder)
                shell.run("save-project")
                shell.run("close-project")
                outcome = failure(binaries, folder, env)
                check(not outcome["passed"] and outcome["reason"] == reason and 0 < outcome["ticks"] <= 600,
                      f"{case}: expected {reason!r}, got {outcome}")
                print(f'{case} at tick {outcome["ticks"]} failed as expected. {reason}.', flush=True)
                if case in ("RaisedPlot", "OpenHole"):
                    manifest, = (folder / "terrain").glob("*.json")
                    manifest.rename(manifest.with_suffix(".missing"))
                    missing = failure(binaries, folder, env)
                    check(missing["ticks"] == 0 and "Survey plot needs its terrain grids" in missing["reason"],
                          f"{case}: missing support grid should prevent Play, got {missing}")
                    print(f"{case} without its grid was refused before the first tick.", flush=True)


if __name__ == "__main__":
    main()

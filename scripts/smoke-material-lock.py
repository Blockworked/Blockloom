#!/usr/bin/env python3
"""Play three processes of a Linux Material Lock export on a private Xwayland display."""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time

from Xlib import X, XK, display
from Xlib.ext import xtest
from material_display import private_display, window
from material_lock_oracle import replay, snapshot, verify


def press(x, key, duration=.12):
    code = x.keysym_to_keycode(XK.string_to_keysym(key))
    xtest.fake_input(x, X.KeyPress, code)
    x.sync()
    time.sleep(duration)
    xtest.fake_input(x, X.KeyRelease, code)
    x.sync()


def latest(folder):
    return max(((int(p.name[6:]), p) for p in folder.glob("**/*.living/world-*")
                if p.name[6:].isdigit()), default=(0, None))


def copy_cold(source, destination):
    """Keep the engine's own world and journal together across player upgrades."""
    worlds = [p for p in source.glob("**/*.living/world-*") if p.name[6:].isdigit()]
    if len(worlds) != 1 or destination.is_relative_to(source):
        raise ValueError("Ambiguous cold save: choose one test's cold-data folder and a new output")
    path, = worlds
    journal = path.with_name("since-" + path.name[6:])
    if any(not p.is_file() or p.is_symlink() for p in (path, journal)):
        raise ValueError("Incomplete cold save: keep the original world and matching journal together")
    old = read(snapshot(path))
    if old["supplied"] or old["receipt"]:
        raise ValueError("Wrong starting state: use the wet bank before heating or loading")
    folder = destination / path.parent.relative_to(source)
    folder.mkdir(parents=True)
    for file in (path, journal):
        shutil.copyfile(file, folder / file.name)
        assert file.read_bytes() == (folder / file.name).read_bytes()
    return folder / path.name


def read(saved):
    state, owner = saved["state"], saved["participant"]
    assert state["format"] == 3 and owner["plugin"] == "com.blockworked.voxel"
    field = state["materials"]["field"]
    assert field["tick"] == state["tick"] == state["clock"]
    assert field["sites"] == 3 and field["topology"] >= 3
    cells = field["cells"]
    assert all(0 <= c["water"] <= spec["capacity"] and c["heat"] >= 0
               for c, spec in zip(cells, saved["spec"]["materials"]["cells"], strict=True))
    water = [c["water"] for c in cells]
    assert sum(water) == 10000 and water[2] >= 500 and water[3] > 0
    heat = sum(c["heat"] for c in cells)
    assert heat == field["supplied"] - field["removed"]
    body, = json.loads(owner["payload"])["assemblies"]
    assert body["authority"] == "dynamic"
    tank = body["tank"]
    assert tank["spec"]["owner"] == "cistern" and tank["spec"]["grams_per_unit"] == 10000
    receipt = tank["receipt"]
    if receipt:
        assert receipt["command"]["sequence"] == 1
        assert receipt["command"]["field_tick"] <= state["tick"]
        assert receipt["stored"] == receipt["command"]["amount"] == water[5] == 3200
    else:
        assert water[5] == 0
    return dict(tick=state["tick"], physics=owner["fixed_tick"], first=cells[2]["first_wet"],
                sites=field["sites"], topology=field["topology"], water=water, heat=heat,
                supplied=field["supplied"], removed=field["removed"], receipt=receipt,
                rotation=body["rotation"], spin=body["angular_velocity"], position=body["position"])


def checkpoint(x, player, home, out, name):
    n, _ = latest(home)
    press(x, "k")
    until = time.monotonic() + 5
    while player.poll() is None and time.monotonic() < until:
        serial, path = latest(home)
        if serial > n:
            data = path.read_bytes()
            copy = out / f"{name}.world"
            copy.write_bytes(data)
            state = read(snapshot(copy))
            print(json.dumps({name: state}), flush=True)
            return state
        time.sleep(.025)
    raise RuntimeError(f"No new save at {name}: inspect the player log and the save indicator")


def play(exe, out, seat, x, phase, saves, adapter):
    home = out / "data"
    stats = out / f"{phase}.json"
    env = dict(seat, BLOCKLOOM_DATA_DIR=str(home), BLOCKLOOM_SERVER="direct",
               BLOCKLOOM_PROFILE_SECONDS="20" if phase == "wet" else "13",
               BLOCKLOOM_PROFILE_WARMUP="1",
               BLOCKLOOM_PROFILE_OUT=str(stats), BLOCKLOOM_PROFILE_VSYNC="1")
    log_path = out / f"{phase}.log"
    with log_path.open("w") as log, subprocess.Popen([exe], env=env, stdout=log,
                                                    stderr=subprocess.STDOUT) as player:
        try:
            view = window(x, player)
            time.sleep(3)

            def picture(name):
                path = out / f"{name}.png"
                subprocess.run(["import", "-window", str(view.id), path],
                               env=env, check=True, timeout=10)
                return path

            def save(name):
                saves[name] = checkpoint(x, player, home, out, name)
                time.sleep(.25)
                picture(name)

            if phase == "wet":
                press(x, "v")
                time.sleep(.6)
                press(x, "e")
                time.sleep(3)
                save("cold")
                assert saves["cold"]["supplied"] == 0
                press(x, "h")
                time.sleep(.6)
                picture("unsaved")
                # Interrupt only this private player, after the save and before another K.
                player.kill()
                assert player.wait(5) == -signal.SIGKILL
                assert latest(home)[1].read_bytes() == (out / "cold.world").read_bytes()
                return
            if phase == "heat":
                press(x, "b")
                time.sleep(.3)
                save("recovered")
                assert saves["recovered"]["supplied"] == 0 and not saves["recovered"]["receipt"]
                press(x, "h")
                time.sleep(2.1)
                press(x, "b")
                time.sleep(.5)
                save("loaded")
                assert saves["loaded"]["receipt"] and saves["loaded"]["supplied"] >= 1250
            else:
                press(x, "b")
                time.sleep(1)
                save("landed")
                loaded, landed = saves["loaded"], saves["landed"]
                assert loaded["receipt"] == landed["receipt"] and loaded["heat"] > landed["heat"]
                assert abs(landed["rotation"][0]) > .1
                assert landed["position"] != loaded["position"]
                press(x, "w", 4.6)
                time.sleep(.3)
                # Read the ordinary goal caption, which requires a crossing and a missing tip.
                path = picture("goal")
                crop = subprocess.check_output(["magick", path, "-gravity", "South", "-crop",
                    "600x40+0+20", "-colorspace", "Gray", "-resize", "250%", "-negate",
                    "-threshold", "55%", "png:-"], timeout=10)
                text = subprocess.check_output(["tesseract", "-", "stdout", "--psm", "7"],
                                               input=crop, timeout=10).decode()
                print(text.strip(), flush=True)
                assert "lock complete" in text.lower() and "gold marker" in text.lower()
            assert player.wait(25) == 0
        finally:
            if player.poll() is None:
                player.terminate()
    profile = json.loads(stats.read_text())
    m = profile["materials"]
    assert adapter.lower() in profile["adapter"]["name"].lower() and profile["gpu_samples"] > 0
    assert m["cells"] == 6 and m["mass_accepted"] == (1 if phase == "heat" else 0)
    assert not m["refused"] and not m["owed"]
    print(json.dumps({phase: m}), flush=True)
    return profile


def stage_pairs(exe, out, seat, x, pairs, adapter):
    """Compare the first transfer in new processes from one real cold save."""
    with tempfile.TemporaryDirectory(dir=out) as temp:
        clone = Path(temp) / "export"
        shutil.copytree(exe.parent, clone)
        player = clone / ".blockloom-player"
        if not player.is_file() or player.samefile(exe.parent / player.name):
            raise RuntimeError("No private player copy: use a Linux folder export")
        with player.open("rb") as stream, (out / "pairs.jsonl").open("x") as rows:
            os.fsync(stream.fileno())
            for pair in range(pairs):
                for hint in (("read", "evict") if pair % 2 else ("evict", "read")):
                    folder = out / f"{pair}-{hint}"
                    shutil.copytree(out / "data", folder / "data")
                    # Apply the hint only to this disposable executable.
                    if hint == "read":
                        stream.seek(0)
                        while stream.read(1024 * 1024):
                            pass
                    else:
                        os.posix_fadvise(stream.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
                    result = play(clone / exe.name, folder, seat, x, "heat", {}, adapter)
                    matched = verify([snapshot(out / "cold.world"), snapshot(folder / "recovered.world"),
                                      snapshot(folder / "loaded.world")])
                    stage, readback = result["materials"]["mass_thread"]
                    assert not stage["readback"] and readback["readback"]
                    print(json.dumps(dict(pair=pair, hint=hint, stage=stage, readback=readback,
                                          replay=matched, main_ms=result["main_ms"],
                                          frame_ms=result["frame_ms"])), file=rows, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path, help="exported Linux game beside its game folder")
    parser.add_argument("out", type=Path, help="new output directory")
    parser.add_argument("--adapter", default="")
    parser.add_argument("--stage-pairs", type=int, default=0,
                        help="repeat first loading with alternate Linux executable cache hints")
    parser.add_argument("--resume-cold", type=Path,
                        help="cold-data from an earlier run of the same project, before heat")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Disabled assertions: run without -O")
    exe = args.executable.resolve()
    out = args.out.resolve()
    if args.stage_pairs < 0 or (args.stage_pairs and out.is_relative_to(exe.parent)):
        parser.error("Invalid trial folder or count: use a nonnegative count outside the export")
    out.mkdir()
    saves = {}
    with private_display(out) as seat:
        x = display.Display(seat["DISPLAY"])
        try:
            if args.resume_cold:
                path = copy_cold(args.resume_cold.resolve(), out / "data")
                shutil.copyfile(path, out / "cold.world")
                saves["cold"] = read(snapshot(path))
            else:
                play(exe, out, seat, x, "wet", saves, args.adapter)
            backup = copy_cold(out / "data", out / "cold-data")
            assert backup.read_bytes() == (out / "cold.world").read_bytes()
            if args.stage_pairs:
                stage_pairs(exe, out, seat, x, args.stage_pairs, args.adapter)
            for phase in ("heat", "settle"):
                play(exe, out, seat, x, phase, saves, args.adapter)
        finally:
            x.close()
    ticks = [r["tick"] for r in saves.values()]
    assert ticks == sorted(set(ticks))
    assert len({r["first"] for r in saves.values()}) == 1 and saves["cold"]["first"] is not None
    replay(out)
    (out / "saves.json").write_text(json.dumps(saves, indent=2) + "\n")


if __name__ == "__main__":
    main()

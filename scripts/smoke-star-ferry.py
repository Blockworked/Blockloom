#!/usr/bin/env python3
"""Play the relay with X11 key events on a private display, stop, resume and win."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import runpy
import signal
import subprocess as sp
import sys
import tempfile
import time


HERE = Path(__file__).resolve().parent
CHECKER = runpy.run_path(HERE / "check-cohort-trace.py")


@contextmanager
def display(home):
    env = dict(os.environ, HOME=str(home), XDG_RUNTIME_DIR=str(home), XDG_SESSION_TYPE="x11",
               XDG_CONFIG_HOME=str(home / "config"), XDG_DATA_HOME=str(home / "data"),
               XDG_CACHE_HOME=str(home / "cache"), BLOCKLOOM_DATA_DIR=str(home / "player"))
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"):
        env.pop(key, None)
    with sp.Popen(["Xvfb", "-displayfd", "1", "-screen", "0", "1280x720x24",
                   "-nolisten", "tcp", "-noreset"], env=env, stdout=sp.PIPE) as x:
        try:
            number = x.stdout.readline().strip()
            if not number.isdigit():
                raise RuntimeError("Xvfb unavailable: install an X server with -displayfd")
            yield dict(env, DISPLAY=f":{int(number)}")
        finally:
            x.terminate()


def read_play(project, session):
    # Observe a single open file across compaction. Leave head verification to the stopped host.
    config = json.loads((project / "project.blockloom").read_text())
    arena = CHECKER["Arena"](config["multiplayer"]["cohort"]["arena"])
    header, *rows = (session / "match.tape").read_bytes().split(b"\n")[:-1]
    replay = CHECKER["Replay"](arena, json.loads(header), False)
    for row in rows:
        replay.advance(json.loads(row))
    return replay


def verify(args, env, project, session):
    native = json.loads(sp.check_output([args.runtime, "--cohort-verify", project, session],
                                       env=env, timeout=30))
    CHECKER["check"](project, session)
    replay = read_play(project, session)
    assert replay.state == native["state"] and replay.prefix == bytes(native["prefix"])
    assert replay.cursor == native["event_cursor"]
    return native


def keys(env, *args):
    sp.run(["xdotool", *args], env=env, check=True, timeout=5)


def focus(env, window):
    keys(env, "windowfocus", "--sync", window)
    time.sleep(.35)


def windows(env, host):
    for _ in range(450):
        if host.poll() is not None:
            raise RuntimeError("Match closed during startup: check the player log")
        found = [sp.run(["xdotool", "search", "--onlyvisible", "--name",
                         f"^Star ferry - Player {i}$"], capture_output=True,
                        text=True, env=env, timeout=5).stdout.strip() for i in (1, 2)]
        if all(w.isdecimal() for w in found):
            return found
        time.sleep(.1)
    raise TimeoutError("Both players must reach the installed state: check the display")


def walk_to(project, session, env, seat, key, x, y):
    for _ in range(12):
        state = read_play(project, session).state
        if state["position"][seat] == dict(x=x, y=y):
            return
        keys(env, "keydown", key)
        time.sleep(.035)
        keys(env, "keyup", key)
        time.sleep(.16)
    raise AssertionError(f"Player {seat + 1} did not reach {(x, y)} using {key}: {state}")


def reconnect(args, env, folder):
    project, session = folder / "race", folder / "race-session"
    profile = "confirmed" if args.confirmed else "rollback"
    options = ["sluice"] if args.sluice else []
    sp.run([args.runtime, "--cohort-create", project, profile, *options], env=env, check=True)
    players = []

    def join(seat):
        invite = session / f"player{seat}.invite"
        guest = sp.Popen([args.runtime, "--cohort-join", project, invite], env=env)
        players.append(guest)
        return guest

    def until(predicate):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            replay = read_play(project, session)
            if predicate(replay):
                return replay
            time.sleep(.01)
        raise TimeoutError(f"Seat did not recover at tick {replay.state['tick']}: "
                           f"check generation {replay.lease} and sequences {replay.high}")

    host = sp.Popen([args.runtime, "--cohort-host", project, session], env=env)
    try:
        for _ in range(300):
            if (session / "player2.invite").is_file():
                break
            time.sleep(.1)
        else:
            raise TimeoutError("Missing seat invites: check the host log")
        first, second = join(1), join(2)
        if args.sluice:
            focus(env, windows(env, host)[0])
            walk_to(project, session, env, 0, "d", 3, 5)
            before = until(lambda cut: cut.state["sluice"]["water"] == [0, 36])
            assert before.cursor == 1
        else:
            for i, window in enumerate(windows(env, host)):
                focus(env, window)
                keys(env, "key", "--delay", "60", "space")
                before = until(lambda cut: cut.cursor == i + 1)
        second.kill()
        second.wait(timeout=5)
        replacement = join(2)
        focus(env, windows(env, host)[1])
        current = until(lambda cut: cut.lease > before.lease and cut.high[1] > before.high[1])
        keys(env, "key", "--delay", "60", "Left" if args.sluice else "Right")
        until(lambda cut: cut.state["position"][1] != current.state["position"][1])
        for duration in (75, 122):
            first.send_signal(signal.SIGSTOP)
            try:
                start = read_play(project, session)
                pause = until(lambda cut: cut.state["tick"] >= start.state["tick"] + duration)
            finally:
                first.send_signal(signal.SIGCONT)
            if duration <= CHECKER["WINDOW"]:
                after = until(lambda cut: cut.high[0] > pause.high[0] + 70)
                assert after.lease == start.lease
            else:
                after = until(lambda cut: cut.lease > start.lease and cut.high[0] > pause.high[0])
            assert after.high[1] > pause.high[1]
            assert after.run == before.run and after.cursor == before.cursor
            if args.sluice:
                assert after.state["sluice"] == before.state["sluice"]
            assert first.poll() is None and replacement.poll() is None
            elapsed = pause.state["tick"] - start.state["tick"]
            print(f"Paused for {elapsed} host ticks, lease {start.lease} to {after.lease}, "
                  f"both players advanced, cursor {after.cursor}")
        if args.sluice:
            focus(env, windows(env, host)[0])
            walk_to(project, session, env, 0, "a", 2, 5)
            dry = until(lambda cut: cut.state["sluice"]["water"] == [36, 0])
            assert dry.cursor == 2 and dry.state["sluice"]["first_wet"] == before.state["sluice"]["first_wet"]
            assert dry.state["sluice"]["changed"] > after.state["tick"]
            print(f"Rejoined wet at {after.state['tick']}, drained at {dry.state['tick']}")
    finally:
        for guest in players:
            if guest.poll() is None:
                guest.kill()
                guest.wait(timeout=5)
        if host.poll() is None:
            host.send_signal(signal.SIGINT)
            host.wait(timeout=10)
    assert host.returncode == 0
    assert verify(args, env, project, session)["event_cursor"] == 2


def play(args, env, folder, previous):
    project, session = folder / "arena", folder / "session"
    command = [sys.executable, HERE / "star-ferry.py", "--directory", folder,
               "--runtime", args.runtime]
    if previous is None:
        command.append("--sluice" if args.sluice else "--cooperative")
        if args.confirmed:
            command.append("--confirmed")

    def capture(name):
        if args.screenshots:
            sp.run(["import", "-window", "root", args.screenshots / f"{name}.png"],
                   env=env, check=True, timeout=5)

    def walk(seat, key, x, y):
        walk_to(project, session, env, seat, key, x, y)

    def wait_water(drops):
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            replay = read_play(project, session)
            if replay.state["sluice"]["water"] == [36 - drops, drops]:
                return replay
            time.sleep(.02)
        raise TimeoutError(f"Receiver did not reach {drops} drops: {replay.state}")

    with sp.Popen(command, env=env, start_new_session=True) as host:
        try:
            first, second = windows(env, host)
            focus(env, first)
            if previous is None:
                walk(0, "d", 3, 5)
                if args.sluice:
                    wet = wait_water(36)
                    assert wet.cursor == 1 and wet.state["sluice"]["first_wet"] is not None
                    capture("sluice")
                walk(1, "Left", 8, 5)
                walk(1, "Down", 8, 7)
                focus(env, second)
                walk(0, "d", 8, 5)
                walk(0, "w", 8, 2)
                if not args.sluice:
                    walk(1, "Up", 8, 5)
                capture("relay")
            else:
                replay = read_play(project, session)
                assert replay.run == bytes(previous["run"])
                assert replay.term > previous["lease"]["term"]
                assert replay.cursor == 3
                if args.sluice:
                    # Player 2 holds the inner pad across the saved cut.
                    assert replay.state["score"] == [1, 1]
                    assert replay.state["sluice"] == previous["state"]["sluice"]
                    walk(1, "Up", 8, 5)
                    dry = wait_water(0)
                    assert dry.state["score"] == [1, 2] and dry.cursor == 5
                    assert dry.state["sluice"]["changed"] > previous["state"]["tick"]
                    capture("drained")
                else:
                    assert replay.state["score"] == [1, 2]
                walk(0, "s", 8, 8)
                walk(1, "Up", 8, 2)
                capture("win")
            keys(env, "key", "Escape")
            assert host.wait(timeout=10) == 0
        finally:
            if host.poll() is None:
                os.killpg(host.pid, signal.SIGTERM)
    native = verify(args, env, project, session)
    if not previous:
        assert native["state"]["score"] == ([1, 1] if args.sluice else [1, 2])
        assert native["event_cursor"] == 3
        if args.sluice:
            assert native["state"]["sluice"]["water"] == [0, 36]
    if previous:
        assert native["state"]["score"] == [2, 3]
        assert native["state"]["intermission"] > 0
        rows = [json.loads(line) for line in (session / "match.tape").read_bytes().splitlines()[1:]]
        wins = [r for r in rows if {"Win": {"seat": 1}} in r["effects"]]
        assert len(wins) == 1
        if args.sluice:
            # Walking back across inner pads can cause further wet and dry edges.
            assert native["event_cursor"] >= 8
            assert native["state"]["sluice"]["first_wet"] == previous["state"]["sluice"]["first_wet"]
        else:
            assert native["event_cursor"] == 6 and wins[0]["events_before"] == 4
        number = wins[0]["events_before"] + len(wins[0]["effects"])
        print(f"Team win at tick {wins[0]['tick']}, collection {number - 1} and win {number}")
    return native


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, default=HERE.parent / "target/debug/blockloom-runtime")
    parser.add_argument("--confirmed", action="store_true")
    parser.add_argument("--sluice", action="store_true",
                        help="hold the finite pump open across a save and verify the return")
    parser.add_argument("--reconnect", action="store_true",
                        help="also replace a standalone client and suspend its partner")
    parser.add_argument("--screenshots", type=Path, help="save both views to a new directory")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Checks are disabled: run Python without -O")
    if args.screenshots:
        args.screenshots.mkdir()
    with tempfile.TemporaryDirectory(prefix="ferry-smoke-") as temp:
        folder = Path(temp)
        with display(folder) as env:
            first = play(args, env, folder, None)
            play(args, env, folder, first)
            if args.reconnect:
                reconnect(args, env, folder)


if __name__ == "__main__":
    main()

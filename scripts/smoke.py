#!/usr/bin/env python3
"""End-to-end smoke flows through blockloom-shell.

Each flow makes a project, edits it, undoes and redoes, plays it in a real
runtime, checks that the world moved and logged no errors, stops, builds the
game for this machine and runs the built player for a few seconds.

    python3 scripts/smoke.py [--shell PATH] [--attach] [--keep] [flow ...]

Without --attach the shell hosts its own backend and starts the runtime as a
child (it needs a display: Xvfb works). With --attach it drives a running
editor instead, which is how the nightly run checks the editor's own Play.
Exits nonzero on the first failed check.
"""

import argparse
import contextlib
import json
import os
import pathlib
import queue
import shutil
import subprocess
import sys
import tempfile
import time
import threading
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


class Failed(Exception):
    pass


class Shell:
    def __init__(self, exe, attach, env):
        args = [str(exe)] + (["--attach"] if attach else [])
        self.proc = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env, bufsize=1
        )

    def run(self, line, ok=True):
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        out = self.proc.stdout.readline()
        if not out:
            raise Failed(f"shell exited during: {line}")
        reply = json.loads(out)
        if ok and not reply.get("ok"):
            raise Failed(f"{line} -> {reply.get('error')}")
        return reply

    def close(self):
        try:
            self.proc.stdin.write("exit\n")
            self.proc.stdin.flush()
            self.proc.wait(timeout=30)
        except Exception:
            self.proc.kill()


def check(cond, message):
    if not cond:
        raise Failed(message)


def actors(state):
    project = state.get("project") or {}
    found = project.get("actors")
    if found is None:
        scene = next((s for s in project.get("scenes", []) if s.get("actors") is not None), {})
        found = scene.get("actors", [])
    return found


def errors(state):
    return [line for line in state.get("log", []) if line.get("level") == "error"]


def pose(status):
    return {a["id"]: a["position"] + a["rotation"] for a in status.get("actors") or []}


def moved(first, now):
    return [i for i in first if i in now and max(abs(a - b) for a, b in zip(first[i], now[i])) > 0.05]


def play(shell, seconds, timeout):
    """Press Play and wait, within `timeout`, until an actor has moved and `seconds` more game time passed."""
    shell.run("run-project")
    first, since, deadline = None, None, time.monotonic() + timeout
    while time.monotonic() < deadline:
        state = shell.run("sync-status")["state"]
        status = state.get("status") or {}
        check(not errors(state), f"run logged errors: {errors(state)[:3]}")
        if first is None and status.get("actors"):
            first = pose(status)
        # A software renderer can spend a while warming up before the first tick.
        if first is not None and since is None and moved(first, pose(status)):
            since = status.get("time", 0)
        if since is not None and status.get("time", 0) >= since + seconds:
            shell.run("stop-project")
            return
        time.sleep(0.25)
    shell.run("stop-project", ok=False)
    what = "nothing moved" if since is None else f"the game did not run {seconds}s more"
    raise Failed(f"{what} within {timeout}s of pressing Play")


def run_player(folder, seconds, env):
    """Start a built game and check it is still alive after `seconds`."""
    exe = next(
        (p for p in folder.iterdir() if p.is_file() and os.access(p, os.X_OK) and p.suffix in ("", ".exe")),
        None,
    )
    check(exe is not None, f"no player in {folder}")
    log = folder / "smoke-player.log"
    with open(log, "w") as out:
        proc = subprocess.Popen([str(exe)], stdout=out, stderr=subprocess.STDOUT, env=env)
        time.sleep(seconds)
        alive = proc.poll() is None
        proc.kill()
        proc.wait()
    text = log.read_text(errors="replace")
    check(alive, f"the built game exited early:\n{text[-2000:]}")
    check("panicked" not in text, f"the built game panicked:\n{text[-2000:]}")


def flow_playground(shell, work, mode, env, args):
    name = f"Smoke {mode}"
    shell.run(f'create-project name="{name}" location="{work}" mode={mode} sample=physics-playground')
    state = shell.run("sync-status")["state"]
    before = actors(state)
    check(before, "the sample has no actors")

    # An edit, its undo and its redo.
    target = before[0]
    shell.run(f'rename-actor actorId="{target["id"]}" name="Renamed"')
    renamed = {a["id"]: a["name"] for a in actors(shell.run("sync-status")["state"])}
    check(renamed[target["id"]] == "Renamed", "rename did not land")
    shell.run("undo")
    undone = {a["id"]: a["name"] for a in actors(shell.run("sync-status")["state"])}
    check(undone[target["id"]] == target["name"], "undo did not restore the name")
    shell.run("redo")
    shell.run("undo")
    count = len(actors(shell.run(f'add-actor shape={"Cuboid" if mode == "ThreeD" else "Rect"} name=Extra')["state"]))
    check(count == len(before) + 1, "add-actor did not add one actor")
    shell.run("save-project")

    play(shell, args.seconds, args.timeout)

    out = work / f"build-{mode}"
    shell.run(f'build-game path="{out}"')
    folders = [p for p in out.iterdir() if p.is_dir()]
    check(folders, f"build wrote no folder in {out}")
    run_player(folders[0], args.player_seconds, env)
    shell.run("close-project")


def write_script(shell, actor, source):
    path = shell.run("create-script " + json.dumps({"actorId": actor}))["result"]
    shell.run("write-text-asset " + json.dumps({"path": path, "text": source}))
    state = shell.run("check-script " + json.dumps({"actorId": actor, "path": path}))["state"]
    problems = errors(state)
    check(not problems, f"{path} failed to compile: {problems[-1:]}")


def flow_scripted(shell, work, mode, env, args):
    """A project whose actor is driven by a Rust script: the editor compiles it
    on Play, so this flow needs a rustc. The world runs in its own process for
    a scripted project, which is what keeps a faulting script off the editor."""
    name = f"Smoke script {mode}"
    shell.run(f'create-project name="{name}" location="{work}" mode={mode}')
    shape = "Cuboid" if mode == "ThreeD" else "Rect"
    actor = shell.run(f"add-actor shape={shape} name=Walker")["result"]
    step = 0.05 if mode == "ThreeD" else 5.0
    source = (
        "use blockloom::*;\n"
        "fn tick(me: &Actor, _dt: f32) {\n"
        f"    let pose = me.pose();\n"
        f"    me.go_to(pose.position[0] + {step}, pose.position[1], pose.position[2]);\n"
        "}\n"
        "blockloom::export!(tick = tick);\n"
    )
    write_script(shell, actor, source)
    play(shell, args.seconds, args.timeout)
    shell.run("close-project")


def flow_blocks(shell, work, env, args):
    """What a run's blocks are doing, as the editor's canvas shows it: one that
    runs every tick, one that waits and one that fails with its reason."""
    shell.run(f'create-project name="Smoke blocks" location="{work}" mode=TwoD')
    actor = actors(shell.run("add-actor shape=Rect name=Busy")["state"])[-1]["id"]
    number = lambda n: {"kind": "Number", "value": n}
    zero = {"kind": "Op", "op": "Div", "args": [number(1), number(0)]}
    loop = {"id": "loop", "type": "Forever", "body": [{"id": "step", "type": "Move", "steps": number(1)}]}
    for x, blocks in (
        (0, [loop]),
        (400, [{"id": "bad", "type": "Move", "steps": zero}, {"id": "nap", "type": "Wait", "duration": number(600)}]),
    ):
        hat = json.dumps({"id": f"hat{x}", "type": "WhenStarted"})
        strand = shell.run(f"add-strand x={x} y=0 instruction={hat}")["result"]
        for index, block in enumerate(blocks, 1):
            path = json.dumps([{"index": index}])
            shell.run(f"add-instruction strandId={strand} path={path} instruction={json.dumps(block)}")
    shell.run("watch-blocks on=true")
    shell.run("run-project")
    want = {"running": ["loop", "step"], "waiting": ["nap"], "failed": {actor: {"bad": "division by zero"}}}
    seen, deadline = None, time.monotonic() + args.timeout
    while time.monotonic() < deadline:
        seen = shell.run("sync-status")["state"].get("block_run") or {}
        if {key: seen.get(key) for key in want} == want:
            break
        time.sleep(0.05)
    else:
        raise Failed(f"the blocks never read as {want}: {seen}")
    # Pausing holds the loop where it stands, once what ran just before it
    # has been told.
    shell.run("pause-project paused=true")
    held, deadline = seen, time.monotonic() + 20
    while (held["running"] or held["waiting"] != ["loop", "nap"]) and time.monotonic() < deadline:
        time.sleep(0.05)
        held = shell.run("sync-status")["state"]["block_run"]
    check(held["waiting"] == ["loop", "nap"] and not held["running"], f"a paused run read {held}")
    shell.run("stop-project")
    after = shell.run("sync-status")["state"]["block_run"]
    check(not after["waiting"] and after["failed"] == want["failed"], f"after Stop it read {after}")
    shell.run("close-project")


def flow_lan(shell, work, env, args):
    """The LAN co-op template hosted from the shell's runtime, and its built
    player joining it as player 2 over loopback."""
    shell.run(f'create-project name="Smoke LAN" location="{work}" mode=TwoD sample=lan-co-op')
    shell.run('set-multiplayer settings={"enabled":true,"max_guests":3,"port":0,"announce":false}')
    out = work / "build-lan"
    shell.run(f'build-game path="{out}"')
    folders = [p for p in out.iterdir() if p.is_dir()]
    check(folders, f"build wrote no folder in {out}")
    shell.run("run-project")
    # A software renderer warms up before the run starts; ask until it has.
    invite, lan, asked, deadline = None, {}, 0.0, time.monotonic() + args.timeout
    while invite is None and time.monotonic() < deadline:
        if not lan.get("open") and time.monotonic() - asked > 2:
            shell.run('open-lan bind="127.0.0.1:0" max_guests=3')
            asked = time.monotonic()
        time.sleep(0.25)
        lan = shell.run("session-status")["result"] or {}
        invite = lan.get("invite")
    check(invite, f"LAN didn't open within {args.timeout}s: {lan.get('error')}")
    folder = folders[0]
    exe = next(
        (p for p in folder.iterdir() if p.is_file() and os.access(p, os.X_OK) and p.suffix in ("", ".exe")),
        None,
    )
    check(exe is not None, f"no player in {folder}")
    private = work / "lan-invite.txt"
    private.touch(mode=0o600, exist_ok=False)
    private.write_text(invite)
    log = work / "smoke-guest.log"
    with open(log, "w") as text:
        guest = subprocess.Popen(
            [str(exe), "--join-file", str(private)],
            stdout=text, stderr=subprocess.STDOUT, env=env,
        )
        try:
            joined, deadline = False, time.monotonic() + args.timeout
            while not joined and time.monotonic() < deadline:
                check(guest.poll() is None, f"the guest exited:\n{log.read_text(errors='replace')[-2000:]}")
                joined = bool((shell.run("session-status")["result"] or {}).get("guests"))
                time.sleep(0.25)
            check(joined, f"the guest never joined within {args.timeout}s")
            shell.run("lock-lan locked=true")
            time.sleep(args.player_seconds)
            locked = shell.run("session-status")["result"]
            check(locked["locked"] and len(locked["guests"]) == 1, "locking lost a guest")
            shell.run("lock-lan locked=false")
            check(guest.poll() is None, f"the guest left:\n{log.read_text(errors='replace')[-2000:]}")
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"the host logged errors: {errors(state)[:3]}")
        finally:
            private.unlink(missing_ok=True)
            guest.kill()
            guest.wait()
    text = log.read_text(errors="replace")
    check("panicked" not in text, f"the guest panicked:\n{text[-2000:]}")
    shell.run("close-lan")
    shell.run("stop-project")
    shell.run("close-project")


@contextlib.contextmanager
def relay_endpoint(exe, work, env, timeout):
    passes = work / "private passes"
    private = passes / "host-1.txt"
    with (work / "relay.log").open("w") as log:
        relay = subprocess.Popen(
            [str(exe), "--relay", "--bind", "127.0.0.1:0", "--passes", str(passes)],
            cwd=exe.parent, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT,
            env=env, text=True)
        try:
            deadline = time.monotonic() + timeout
            while not (private.is_file() and private.read_bytes().endswith(b"\n")):
                check(relay.poll() is None and time.monotonic() < deadline, "relay not ready: check relay.log")
                time.sleep(0.05)
            yield ["--host-pass", str(private)]
            if os.name == "posix":
                relay.terminate()
            else:
                relay.stdin.write("stop\n")
                relay.stdin.flush()
            check(relay.wait(timeout=15) == 0, "unclean relay shutdown")
            check(not private.exists(), "relay left a host pass after stopping")
        finally:
            if relay.poll() is None:
                relay.kill()
                relay.wait()
            private.unlink(missing_ok=True)
    for name in ("server.log", "client.log", "relay.log"):
        data = (work / name).read_bytes()
        check(b"blockloom-host/1|" not in data and b"blockloom-relay/1|" not in data,
              f"private relay credential in {name}")


def flow_server(shell, work, env, args, relay=False):
    """An extracted server ZIP and a separately exported player, restricted to loopback."""
    shell.run(f'create-project name="Server test" location="{work}" mode=ThreeD sample=lan-co-op')
    shell.run('set-multiplayer settings={"enabled":true,"max_guests":2,"port":0,"announce":false}')
    actor = shell.run("add-actor shape=Cuboid name=SeatObserver")["result"]
    source = """
use blockloom::*;
fn event(me: &Actor, event: &Event) {
    if me.hosting_lan() == Some(true) && me.dedicated_server() {
        match event {
            Event::PlayerJoined(1) if me.player_count() == 1 && me.player_connected(1) =>
                eprintln!("SeatObserver joined"),
            Event::PlayerLeft(1) if me.player_count() == 0 && !me.player_connected(1) =>
                eprintln!("SeatObserver left"),
            _ => {}
        }
    }
}
blockloom::export!(event = event);
"""
    write_script(shell, actor, source)
    out = work / "server-builds"
    host = shell.run(f'build-game path="{out}" dedicated=true fast=false')["result"]
    client = shell.run(f'build-game path="{out}"')["result"]
    shell.run("close-project")
    check(host["dir"] != client["dir"], "server and client share an output directory")
    binary = pathlib.Path(host["binary"])
    unpacked = work / "unpacked"
    with zipfile.ZipFile(host["archive"]) as archive:
        check(not any(p.endswith(("join.txt", "server.lock")) for p in archive.namelist()),
              "runtime data leaked into a server archive")
        archive.extractall(unpacked)
        if os.name != "nt":
            info = next(i for i in archive.infolist() if i.filename.split("/")[-1] == binary.name)
            check(info.external_attr >> 16 & 0o111, "server lost executable permissions")
    exe, = unpacked.rglob(binary.name)
    exe.chmod(0o700)
    check((exe.parent / "README.txt").is_file(), "missing server instructions")
    world = work / "private world"
    invite = world / "join.txt"
    headless = dict(env)
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "BLOCKLOOM_DATA_DIR"):
        headless.pop(name, None)
    output = queue.Queue()

    def read_status():
        for line in server.stdout:
            try:
                value = json.loads(line)
            except ValueError:
                continue
            if isinstance(value, dict) and "hosting" in value:
                output.put(value)

    def wait_for(predicate, message):
        deadline = time.monotonic() + args.timeout
        while time.monotonic() < deadline:
            check(server.poll() is None, "server stopped: check server.log")
            if guest:
                check(guest.poll() is None, "guest stopped: check client.log")
            try:
                state = output.get(timeout=0.4)
            except queue.Empty:
                command("status")
                continue
            if state["hosting"] and predicate(state):
                return state
        raise Failed(message)

    def script_saw(event):
        return f"SeatObserver {event}" in (work / "server.log").read_text(errors="replace")

    def command(text):
        server.stdin.write(text + "\n")
        server.stdin.flush()

    launch = relay_endpoint(exe, work, headless, args.timeout) if relay else contextlib.nullcontext(
        ["--bind", "127.0.0.1:0"])
    with launch as endpoint, (work / "server.log").open("w") as log, (work / "client.log").open("w") as player:
        server = subprocess.Popen(
            [str(exe), "--game", ".", "--data", str(world), *endpoint],
            cwd=exe.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=log, env=headless, text=True, bufsize=1)
        guest = None
        try:
            threading.Thread(target=read_status, daemon=True).start()
            wait_for(lambda s: not s["guests"], "server did not become ready")
            check(invite.is_file() and invite.stat().st_size > 0, "missing private invite")
            prefix = b"blockloom-relay/1|" if relay else b"blockloom-lan/1|"
            check(invite.read_bytes().startswith(prefix), "wrong type of game invite")
            if os.name != "nt":
                check(not invite.stat().st_mode & 0o077, "invite is readable by other accounts")
            if not relay:
                before = invite.read_bytes()
                invalid = exe.parent / "private world"
                for data, reason in [(world, b"World already in use"), (invalid, b"would ship with the game")]:
                    refused = subprocess.run(
                        [str(exe), "--game", ".", "--data", str(data), "--bind", "127.0.0.1:0"],
                        cwd=exe.parent, env=headless, input=b"stop\n", capture_output=True, timeout=args.timeout)
                    check(refused.returncode and reason in refused.stderr, "unsafe server save folder accepted")
                check(not invalid.exists(), "server created a folder inside the game")
                check(invite.read_bytes() == before, "second server replaced the private invite")
            guest = subprocess.Popen(
                [client["binary"], "--join-file", str(invite)], stdout=player, stderr=subprocess.STDOUT, env=env)
            live = wait_for(lambda s: len(s["guests"]) == 1 and s["guests"][0]["lastInput"] > 0,
                            "guest never sent input")
            seat = live["guests"][0]
            check(seat["player"] == 1, "headless host reserved Player 1")
            wait_for(lambda s: script_saw("joined"), "server script missed the player joining")
            command("lock")
            wait_for(lambda s: s["locked"] and s["guests"] and s["guests"][0]["lastInput"] > seat["lastInput"],
                     "locking stopped gameplay")
            command("kick " + str(seat["id"]))
            wait_for(lambda s: not s["guests"] and s["locked"], "kick did not free the seat")
            wait_for(lambda s: script_saw("left"), "server script missed the player leaving")
            command("unlock")
            wait_for(lambda s: not s["locked"], "server did not reopen")
            if relay and os.name == "posix":
                server.terminate()
            else:
                command("stop")
            check(server.wait(timeout=30) == 0, "unclean server shutdown")
            check(not invite.exists(), "server left an invite after stopping")
        finally:
            if guest is not None:
                guest.kill()
                guest.wait()
            if server.poll() is None:
                server.kill()
                server.wait()
            invite.unlink(missing_ok=True)


def flow_ways(shell, work, env, args):
    """The samples where characters find their own way: people have to keep arriving."""
    for sample in ("lift-tower", "ferry-crossing", "shifting-ground"):
        shell.run(f'create-project name="{sample}" location="{work}" mode=ThreeD sample={sample}')
        shell.run("run-project")
        deadline, seen = time.monotonic() + args.timeout, set()
        # Two of them, each somewhere it set out for.
        while len(seen) < 2:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"{sample} logged errors: {errors(state)[:3]}")
            for npc in (state.get("status") or {}).get("characters") or []:
                if any(line["text"].startswith("Arrived at") for line in npc["lines"]):
                    seen.add(npc["actor"])
            check(time.monotonic() < deadline, f"nobody got anywhere in {sample}")
            time.sleep(0.25)
        shell.run("stop-project")
        shell.run("close-project")


def flow_machines(shell, work, env, args):
    """The gatehouse: checked, walked through by a body, watched while it plays, then closed and opened again."""
    shell.run(f'create-project name="Gatehouse" location="{work}" mode=ThreeD sample=gatehouse')
    folder = shell.run("sync-status")["state"]["project_path"]

    def machine():
        return next(
            a["id"]
            for a in shell.run("sync-status")["state"]["project"]["actors"]
            if any(c["component"] == "Machine" for c in a["components"])
        )

    def sound(said):
        found = [t["message"] for t in said["troubles"]]
        check(said["ok"] and said["through"] == "yes" and said["neverStuck"] == "yes", f"machine isn't sound: {found}")

    actor = machine()
    sound(shell.run(f"check-machine actorId={actor}")["result"])
    tried = shell.run(f"try-machine actorId={actor}")["result"]
    check(tried["through"], f"nobody gets through: {tried['why']}")
    shell.run(f"open-machine actorId={actor}")
    shell.run("run-project")
    deadline, stops = time.monotonic() + args.timeout, set()
    # The cart goes by itself, so it has to be seen at both ends.
    while len(stops) < 2:
        state = shell.run("sync-status")["state"]
        check(not errors(state), f"run logged errors: {errors(state)[:3]}")
        report = (state.get("status") or {}).get("machine")
        for part in report["view"]["parts"] if report else []:
            if part["id"] == "cart" and part["state"] in ("near", "far"):
                stops.add(part["state"])
        check(time.monotonic() < deadline, f"the cart was only seen at {stops}")
        time.sleep(0.25)
    shell.run("stop-project")
    shell.run("save-project")
    shell.run("close-project")
    shell.run(f'open-project path="{folder}"')
    check(machine() == actor, "the machine has another id once it is opened again")
    sound(shell.run(f"check-machine actorId={actor}")["result"])
    shell.run("close-project")


def flow_captures(shell, work, env, args):
    """A captured workshop: checked, walked through, captured again over an edit, then built with nothing raw in the game."""
    shell.run(f'create-project name="Captured" location="{work}" mode=ThreeD sample=captured-workshop')
    state = shell.run("sync-status")["state"]
    folder = pathlib.Path(state["project_path"])
    path = shell.run("list-captures")["result"]["captures"][0]["capture"]
    said = shell.run(f"check-capture capture={path}")["result"]
    check(len(said["held"]) >= 5, "too few shots were kept out to check with")
    for held in said["held"]:
        check(held["right"] > 0.8 and held["false_solid"] < 0.05, f"it doesn't hold up from {held['id']}: {held}")
    walks = shell.run(f"try-capture capture={path}")["result"]["walks"]
    check(walks and all(w["through"] for w in walks), f"nobody walks through it: {walks}")

    def drum():
        return next(a for a in actors(shell.run("sync-status")["state"]) if a["name"] == "Drum")

    def place(actor):
        return next(c for c in actor["components"] if c["component"] == "Place")

    placement = json.dumps({"position": [1.0, 0.45, 1.5]})
    shell.run(f"set-actor-placement actorId={drum()['id']} placement={placement}")
    moved = place(drum())
    change = json.dumps({"cell": 0.04})
    revision = shell.run(f"edit-capture capture={path} change={change}")["result"]["revision"]
    shell.run(f"adopt-capture capture={path} revision={revision}")
    check(place(drum()) == moved, "capturing it again moved an actor somebody had moved")
    shell.run("save-project")
    shell.run("close-project")
    shell.run(f'open-project path="{folder}"')
    check(place(drum()) == moved, "the moved actor is somewhere else once it is opened again")

    def share(on):
        change = json.dumps({"leave": {"share": on}})
        return shell.run(f"edit-capture capture={path} change={change}")["result"]["revision"]

    share(False)
    refused = shell.run(f'build-game path="{work / "refused"}" fast=false', ok=False)
    check("Workshop" in json.dumps(refused), f"a build took a place that may not be shared: {refused}")
    share(True)
    out = work / "captured-build"
    shell.run(f'build-game path="{out}" fast=false')
    raw = [p for p in (folder / path).parent.rglob("*") if p.is_file() and p.suffix in (".jpg", ".png")]
    check(len(raw) > 60, "the raw photos aren't where they are kept")
    # From past the headers, which any picture of that size shares.
    marks = [(p.name, p.read_bytes()[1200:1264]) for p in raw]
    marks += [(w, w.encode()) for w in ("blockcapture", "references/captures", "south-west-corner", "No real place")]
    count = 0
    for file in (p for p in out.rglob("*") if p.is_file()):
        parts = [(file.name, file.read_bytes())]
        if zipfile.is_zipfile(file):
            with zipfile.ZipFile(file) as inside:
                parts += [(f"{file.name}:{n}", inside.read(n)) for n in inside.namelist()]
        for name, held in parts:
            count += 1
            found = [m for m, mark in marks if mark in held]
            check(not found, f"{name} in the built game holds {found[:3]}")
    check(count > 10, f"only {count} files were looked through")
    built = next(p for p in out.iterdir() if p.is_dir())
    run_player(built, 6, env)
def flow_creatures(shell, work, env, args):
    """The terrarium: a variant tried on real physics, bodies that stand and grow in Play, the same ones after a restart, and a built game."""
    shell.run(f'create-project name="Terrarium" location="{work}" mode=ThreeD sample=terrarium')
    family = shell.run("check-creature-family id=mossback")["result"]
    check(family["ok"], f"mossbacks aren't sound: {family['problems']}")
    found = shell.run('propose-creatures id=stilt wish={"count":1,"seed":5}')["result"]["offers"]
    check(len(found) == 1, "no variant was offered")
    tried = shell.run(f"try-creature variant={found[0]['id']}")["result"]
    check(tried["ok"], f"a stilt doesn't hold up: {tried['why']}")

    def watch(ready, message):
        shell.run("run-project")
        shell.run("watch-living-world on=true person=mossback_1")
        deadline = time.monotonic() + args.timeout
        while time.monotonic() < deadline:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"run logged errors: {errors(state)[:3]}")
            status = state.get("status") or {}
            report = status.get("living")
            if report and status.get("running") and report.get("families") and ready(report):
                shell.run("stop-project")
                return report
            time.sleep(0.25)
        check(False, message)

    def grown(report):
        sound = [m for f in report["families"] for m in f["members"] if m["sound"] and m["mood"]]
        return len(sound) >= 5 and all(f["alive"] for f in report["families"])

    first = watch(grown, "nobody got a sound body")
    lines = {f["id"]: f["versions"] for f in first["families"]}
    # The world went on from where it was, with the same ones in it.
    tick = first["overview"]["tick"]
    again = watch(lambda r: r["overview"]["tick"] > tick and grown(r), "the terrarium didn't come back")
    check({f["id"]: len(f["versions"]) for f in again["families"]} == {k: len(v) for k, v in lines.items()}, "another terrarium came back")
    check(again["person"]["creature"]["line"]["id"] == "mossback_1", "the first mossback is somebody else")
    out = work / "terrarium-build"
    shell.run(f'build-game path="{out}"')
    folder, = [p for p in out.iterdir() if p.is_dir()]
    run_player(folder, args.player_seconds, env)
    shell.run("close-project")


def flow_planets(shell, work, env, args):
    """The round worlds, and then a planet of one's own: made, shaped, played, reopened, given away and built, with no script anywhere."""

    def report(body, ready, message):
        deadline = time.monotonic() + args.timeout
        last = None
        while time.monotonic() < deadline:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"run logged errors: {errors(state)[:3]}")
            last = (state.get("status") or {}).get("planet")
            if last and last["body"] == body and ready(last):
                return last
            time.sleep(0.25)
        raise Failed(f"{message}: {last}")

    def refused(line):
        check(not shell.run(line, ok=False).get("ok"), f"this went through: {line}")

    def text(value):
        return json.dumps(value, separators=(",", ":"))

    def settled(r):
        return r["whole"] and r["waiting"] == 0 and r["seams"] == 0

    shell.run(f'create-project name="Worlds" location="{work}" mode=ThreeD sample=round-worlds')
    for name in ("Seabright", "Ember"):
        seen = shell.run(f"check-planet body={name}")["result"]
        check(not seen["problems"], f"{name} isn't sound: {seen['problems']}")
        check(len(seen["scenes"]) == 2, f"{name} isn't in both scenes")
    shell.run("close-project")

    shell.run(f'create-project name="Own World" location="{work}" mode=ThreeD sample=third-person')
    made = shell.run('create-planet name="Tarn" starter=Moon radius=900 seed=23 at=[12,40]')["result"]
    body = made["body"]
    changes = [
        {"do": "set", "at": "land.mountainHeight", "to": 90},
        {"do": "set", "at": "gravity.surface", "to": 5.5},
        {"do": "feature", "feature": {"name": "Needle", "kind": "Stack", "at": [14, 46], "size": 22, "height": 40}},
        {"do": "site", "site": {"name": "Pit", "at": [11, 38], "cells": 32, "down": 12, "up": 12}},
    ]
    shell.run(f"change-planet body={body} changes={text(changes)}")
    before = shell.run(f"check-planet body={body}")["result"]["planet"]
    # A change that can't be is refused whole.
    bad = [{"do": "set", "at": "radius", "to": 1200}, {"do": "set", "at": "land.mountainHeight", "to": 1e9}]
    refused(f"change-planet body={body} changes={text(bad)}")
    check(shell.run(f"check-planet body={body}")["result"]["planet"] == before, "a refused change left something")
    shell.run("hold-planet-tool tool=raise size=18 amount=6")
    shell.run(f"stroke-planet body={body} along=[[13,42],[13,43]]")
    raised = shell.run(f"check-planet body={body}")["result"]["planet"]
    check(raised.get("strokes") and not before.get("strokes"), "the brush left nothing")
    shell.run("undo")
    check(shell.run(f"check-planet body={body}")["result"]["planet"] == before, "undo left the stroke")
    shell.run("redo")

    # Whole, without a gap, and something to stand on that pulls as it says.
    shell.run(f"watch-planet body={body} seams=true support=true gravity=true")
    shell.run("run-project")
    near = report(body, lambda r: settled(r) and r["stood_on"] > 0, "nothing to stand on")
    check(abs(near["pull"] - 5.5) < 0.1, f"it pulls with {near['pull']}")
    shell.run("stop-project")
    shell.run("save-project")

    # Given away, refused when it is from a newer Blockloom, and back.
    file = work / "tarn.blockplanet"
    shell.run(f'export-planet body={body} path="{file}"')
    newer = json.loads(file.read_text())
    newer["format"] = 999
    odd = work / "newer.blockplanet"
    odd.write_text(json.dumps(newer))
    refused(f'import-planet path="{odd}"')
    shell.run(f'import-planet path="{file}" replace=true')
    check(shell.run(f"check-planet body={body}")["result"]["planet"] == raised, "it came back changed")
    shell.run("save-project")
    shell.run("close-project")
    shell.run(f'open-project path="{work / "Own World"}"')
    check(shell.run(f"check-planet body={body}")["result"]["planet"] == raised, "it was saved as something else")

    out = work / "planet-build"
    shell.run(f'build-game path="{out}" fast=false')
    folder, = [p for p in out.iterdir() if p.is_dir()]
    run_player(folder, args.player_seconds, env)
    shell.run("close-project")


def flow_star_system(shell, work, env, args):
    """A star, a planet and a moon: changed, looked ahead at, played, warped through an eclipse, saved, and built."""

    def text(value):
        return json.dumps(value, separators=(",", ":"))

    def refused(line):
        check(not shell.run(line, ok=False).get("ok"), f"this went through: {line}")

    def system():
        return shell.run("sync-status")["state"]["project"]["celestial"]

    def report(ready, message, kind="played"):
        deadline, last = time.monotonic() + args.timeout, None
        while time.monotonic() < deadline:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"run logged errors: {errors(state)[:3]}")
            last = (state.get("status") or {}).get("system")
            if last and last["kind"] == kind and ready(last):
                return last
            time.sleep(0.2)
        raise Failed(f"{message}: {last}")

    def ask(what):
        shell.run(f"ask-star-system ask={text(what)}")

    # A planet of one's own gets a star, and every change is one step back.
    shell.run(f'create-project name="Own Star" location="{work}" mode=ThreeD sample=third-person')
    refused("create-star-system")
    body = shell.run('create-planet name="Tarn" starter=Moon radius=900 seed=23')["result"]["body"]
    shell.run("create-star-system")
    check(not shell.run("check-star-system")["result"]["problems"], "a new star system isn't sound")
    first = system()
    star = first["bodies"][0]["id"]
    shell.run(f"change-star-system changes={text([{'do': 'set', 'at': f'bodies.{star}.star.power', 'to': 3e15}])}")
    check(system()["bodies"][0]["star"]["power"] == 3e15, "the power wasn't set")
    shell.run("undo")
    check(system() == first, "undo left something")
    shell.run("redo")
    mixed = [{"do": "set", "at": f"bodies.{body}.mass", "to": 1e17}, {"do": "set", "at": f"bodies.{body}.mass", "to": -1}]
    before = system()
    refused(f"change-star-system changes={text(mixed)}")
    check(system() == before, "a refused change left something")
    digest = shell.run("check-star-system")["result"]["digest"]
    twice = f"change-star-system changes={text([mixed[0]])} digest={text(digest)}"
    shell.run(twice)
    refused(twice)
    shell.run("undo")
    ahead = shell.run("preview-star-system seconds=600 points=32")["result"]
    check(ahead["kind"] == "forecast" and len(ahead["ahead"]["lines"]) == 2, f"no forecast: {ahead}")
    check(system() == before, "looking ahead changed the project")
    file = work / "own.blocksystem"
    shell.run(f'export-star-system path="{file}"')
    newer = json.loads(file.read_text())
    newer["format"] = 999
    odd = work / "newer.blocksystem"
    odd.write_text(json.dumps(newer))
    refused(f'import-star-system path="{odd}" replace=true')
    shell.run("save-project")
    shell.run("close-project")
    shell.run(f'open-project path="{work / "Own Star"}"')
    check(system() == before, "it was saved as something else")
    shell.run("close-project")

    # The sample: an eclipse at the landing and none at the far shore.
    shell.run(f'create-project name="Star" location="{work}" mode=ThreeD sample=star-system')
    authored = system()
    eclipses = shell.run("preview-star-system seconds=600")["result"]["eclipses"]
    first, second = eclipses[0]["next"], eclipses[1]["next"]
    check(first and 55 < first[0]["begins"] < 67 < first[0]["ends"], f"no eclipse ahead at the landing: {eclipses}")
    check(not second, f"an eclipse ahead at the far shore: {eclipses}")
    shell.run("watch-star-system on=true")
    shell.run("run-project")
    report(lambda r: 1 < r["seconds"] < 50, "it didn't begin at the start")
    ask({"pause": True})
    held = report(lambda r: r["pace"]["paused"], "it didn't hold")
    ask({"step": 67 - held["seconds"]})
    dark = report(lambda r: r["seconds"] > 66.9 and r["owed"] == 0, "it didn't go on to the eclipse")
    camp, far = dark["posts"][0]["light"], dark["posts"][1]["light"]
    check(camp[0] < 0.2 * camp[1], f"no eclipse at the landing: {camp}")
    check(far[0] == far[1] > 0, f"a shadow on the far shore: {far}")
    power = {"power": {"body": star, "watts": 1e15}}
    seen = dark["generation"]
    ask({"change": {"seen": seen, "change": power}})
    after = report(lambda r: r["generation"] > seen, "the star wasn't changed")
    check(abs(after["bodies"][0]["power"] / 1e15 - 1) < 1e-9, "the star has another power")
    ask({"pause": False})
    ask({"speed": 60})
    gone = report(lambda r: r["seconds"] > 195, "it didn't speed up")
    time.sleep(3)
    shell.run("stop-project")
    check(system() == authored, "playing changed the project")
    shell.run("run-project")
    again = report(lambda r: r["seconds"] > 1, "it didn't run again")
    check(again["seconds"] >= gone["seconds"] - 130, f"it began again at {again['seconds']}, not {gone['seconds']}")
    check(abs(again["bodies"][0]["power"] / 1e15 - 1) < 1e-9, "the change was lost")
    shell.run("stop-project")
    shell.run("save-project")

    out = work / "star-build"
    shell.run(f'build-game path="{out}" fast=false')
    folder, = [p for p in out.iterdir() if p.is_dir()]
    run_player(folder, args.player_seconds, env)
    shell.run("close-project")


def flow_star_system_lan(shell, work, env, args):
    """A star system hosted for guests: one who comes late, drops out without a word and comes back."""
    shell.run(f'create-project name="Shared Star" location="{work}" mode=ThreeD sample=star-system')
    shell.run('set-multiplayer settings={"enabled":true,"max_guests":2,"port":0,"announce":false}')
    out = work / "star-lan"
    shell.run(f'build-game path="{out}" fast=false')
    folder, = [p for p in out.iterdir() if p.is_dir()]
    exe = next(p for p in folder.iterdir() if p.is_file() and os.access(p, os.X_OK) and p.suffix in ("", ".exe"))
    shell.run("run-project")

    def wait(ready, message, seconds=args.timeout):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"the host logged errors: {errors(state)[:3]}")
            system = (state.get("status") or {}).get("system")
            session = shell.run("session-status")["result"] or {}
            if system and ready(system, session):
                return system, session
            time.sleep(0.25)
        raise Failed(message)

    shell.run("watch-star-system on=true")
    wait(lambda system, session: system["seconds"] > 1, "the host didn't start")
    shell.run('open-lan bind="127.0.0.1:0" max_guests=2')
    _, session = wait(lambda system, session: session.get("invite"), "LAN didn't open")
    # Late: the system is at its eclipse and the star has been changed.
    shell.run('ask-star-system ask={"speed":30}')
    wait(lambda system, session: system["seconds"] > 61, "the host got to no eclipse")
    shell.run('ask-star-system ask={"speed":1}')
    private = work / "star-invite.txt"
    private.touch(mode=0o600, exist_ok=False)
    private.write_text(session["invite"])
    log = work / "star-guest.log"
    try:
        for round_ in range(2):
            with open(log, "a") as text:
                guest = subprocess.Popen([str(exe), "--join-file", str(private)], stdout=text, stderr=subprocess.STDOUT, env=env)
            try:
                wait(lambda system, session: session.get("guests"), f"guest {round_ + 1} never joined")
                before, _ = wait(lambda *_: True, "")
                time.sleep(args.player_seconds)
                check(guest.poll() is None, f"the guest left:\n{log.read_text(errors='replace')[-2000:]}")
                after, _ = wait(lambda system, session: session.get("guests"), "the guest was dropped")
                check(after["seconds"] > before["seconds"], "a guest stopped the system")
                check(after["generation"] == before["generation"], "a guest changed the system")
            finally:
                guest.kill()
                guest.wait()
            wait(lambda system, session: not session.get("guests"), "a guest who is gone kept its seat")
    finally:
        private.unlink(missing_ok=True)
    check("panicked" not in log.read_text(errors="replace"), "the guest panicked")
    shell.run("close-lan")
    shell.run("stop-project")
    shell.run("close-project")


def flow_living(shell, work, env, args):
    """A river going by, then two villages going on between runs, over a restart, and on a server that is killed."""

    def watch(ready, message, region="ashford"):
        shell.run("run-project")
        shell.run(f"watch-living-world on=true region={region}")
        deadline, start = time.monotonic() + args.timeout, None
        while time.monotonic() < deadline:
            state = shell.run("sync-status")["state"]
            check(not errors(state), f"run logged errors: {errors(state)[:3]}")
            status = state.get("status") or {}
            report = status.get("living")
            # The last run's report can still come in late, so this one has to move.
            if report and status.get("running"):
                tick = report["overview"]["tick"]
                start = tick if start is None else start
                if tick > start and ready(report):
                    return report
            time.sleep(0.25)
        raise Failed(message)

    shell.run(f'create-project name="Valley" location="{work}" mode=TwoD sample=thaw-valley')
    river = watch(lambda r: r["overview"]["trips"], "no water left the high field", "high_field")
    check(river["region"]["id"] == "high_field", "no field up close")
    shell.run("stop-project")
    # Only the server side of a game sees its world, so it has to say what is wrong itself.
    snow = next(a["id"] for a in shell.run("sync-status")["state"]["project"]["actors"] if a["name"] == "Snow")
    shell.run(f"remove-actor actorId={snow}")
    shell.run("run-project")
    deadline = time.monotonic() + args.timeout
    while not any("Snow" in str(e) for e in errors(shell.run("sync-status")["state"])):
        check(time.monotonic() < deadline, "nobody said that Snow is missing")
        time.sleep(0.25)
    shell.run("stop-project")
    shell.run("close-project")

    shell.run(f'create-project name="Villages" location="{work}" mode=ThreeD sample=two-villages')
    first = watch(lambda r: r["overview"]["tick"] > 12, "the living world stood still")
    check(first["region"]["id"] == "ashford" and first["region"]["rules"], "no region up close")
    check([p["name"] for p in first["overview"]["people"]][:2] == ["Mara", "Odo"], "wrong people")
    shell.run("stop-project")
    again = watch(lambda r: True, "the living world didn't come back")
    check(again["overview"]["tick"] >= first["overview"]["tick"], "the living world began again")
    shell.run("restart-living-world")
    deadline, now, last = time.monotonic() + args.timeout, again, again
    while now["overview"]["tick"] >= last["overview"]["tick"]:
        check(time.monotonic() < deadline, "the living world didn't start over")
        time.sleep(0.1)
        status = shell.run("sync-status")["state"].get("status") or {}
        last, now = now, status.get("living") or now
    shell.run("stop-project")

    shell.run('set-multiplayer settings={"enabled":true,"max_guests":2,"port":0,"announce":false}')
    out = work / "living-server"
    host = shell.run(f'build-game path="{out}" dedicated=true fast=false')["result"]
    shell.run("close-project")
    binary, world = pathlib.Path(host["binary"]), work / "living data"
    headless = {k: v for k, v in env.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "BLOCKLOOM_DATA_DIR")}

    def serve(ticks, kill):
        """Runs the server with nobody on for some world ticks and answers the first and last."""
        with (work / "living-server.log").open("a") as log:
            server = subprocess.Popen(
                [str(binary), "--game", ".", "--data", str(world), "--bind", "127.0.0.1:0"],
                cwd=binary.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
                env=headless, text=True, bufsize=1)
            seen = queue.Queue()

            def read():
                for line in server.stdout:
                    with contextlib.suppress(ValueError):
                        seen.put(json.loads(line))

            threading.Thread(target=read, daemon=True).start()
            try:
                start, now, deadline = None, None, time.monotonic() + args.timeout
                while start is None or now < start + ticks:
                    check(server.poll() is None, "server stopped: check living-server.log")
                    check(time.monotonic() < deadline, "the server's living world stood still")
                    server.stdin.write("status\n")
                    server.stdin.flush()
                    time.sleep(0.3)
                    while not seen.empty():
                        living = seen.get().get("livingWorld")
                        if living:
                            check(not living["trouble"], living["trouble"])
                            start = living["tick"] if start is None else start
                            now = living["tick"]
                if kill:
                    server.kill()
                    server.wait()
                    # A clean stop does this itself.
                    (world / "join.txt").unlink()
                else:
                    server.stdin.write("stop\n")
                    server.stdin.flush()
                    check(server.wait(timeout=30) == 0, "unclean server shutdown")
                return start, now
            finally:
                if server.poll() is None:
                    server.kill()
                    server.wait()

    # Marks are five seconds apart, so a killed server loses a few ticks and no more.
    _, killed = serve(24, kill=True)
    back, stopped = serve(6, kill=False)
    check(killed - 14 <= back, f"killed at tick {killed} and back at {back}")
    last, _ = serve(1, kill=False)
    check(last >= stopped, f"stopped at tick {stopped} and back at {last}")


FLOWS = {
    "playground-3d": lambda s, w, e, a: flow_playground(s, w, "ThreeD", e, a),
    "playground-2d": lambda s, w, e, a: flow_playground(s, w, "TwoD", e, a),
    "scripted-3d": lambda s, w, e, a: flow_scripted(s, w, "ThreeD", e, a),
    "blocks": flow_blocks,
    "lan": flow_lan,
    "living": flow_living,
    "captures": flow_captures,
    "machines": flow_machines,
    "creatures": flow_creatures,
    "planets": flow_planets,
    "star-system": flow_star_system,
    "star-system-lan": flow_star_system_lan,
    "ways": flow_ways,
    "server": flow_server,
    "relay": lambda s, w, e, a: flow_server(s, w, e, a, relay=True),
}


def find_shell():
    for profile in ("debug", "release"):
        exe = ROOT / "target" / profile / ("blockloom-shell.exe" if os.name == "nt" else "blockloom-shell")
        if exe.exists():
            return exe
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("flows", nargs="*", default=list(FLOWS))
    parser.add_argument("--shell", type=pathlib.Path, default=None)
    parser.add_argument("--attach", action="store_true")
    parser.add_argument("--keep", action="store_true", help="keep the work folder")
    parser.add_argument("--seconds", type=float, default=2.0, help="game time to play")
    parser.add_argument("--timeout", type=float, default=180.0, help="wall time to reach it")
    parser.add_argument("--player-seconds", type=float, default=5.0)
    args = parser.parse_args()

    exe = args.shell or find_shell()
    if exe is None:
        sys.exit("No blockloom-shell; build the workspace or pass --shell.")
    work = pathlib.Path(tempfile.mkdtemp(prefix="blockloom-smoke-"))
    env = dict(os.environ)
    if not args.attach:
        env.setdefault("BLOCKLOOM_DATA_DIR", str(work / "data"))
        env.setdefault("BLOCKLOOM_RUNTIME", "process")

    failures = 0
    for name in args.flows:
        if name not in FLOWS:
            sys.exit(f"Unknown flow {name}; known: {', '.join(FLOWS)}")
        shell = Shell(exe, args.attach, env)
        started = time.monotonic()
        try:
            FLOWS[name](shell, work, env, args)
            print(f"ok   {name} ({time.monotonic() - started:.0f}s)")
        except (Failed, json.JSONDecodeError) as e:
            failures += 1
            print(f"FAIL {name}: {e}")
        finally:
            shell.close()
    if args.keep or failures:
        print(f"work folder: {work}")
    else:
        shutil.rmtree(work, ignore_errors=True)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Keyboard and AT-SPI smoke for the desktop Room layout dialog on private X11."""
import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import subprocess as sp
import sys
import tempfile
import time

import dbus
from PIL import ImageGrab

PROPS = "org.freedesktop.DBus.Properties"
ACCESSIBLE = "org.a11y.atspi.Accessible"


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except sp.TimeoutExpired:
        process.kill()
        process.wait()


def launch(exe, out, player, scale, script=__file__):
    label = "Room layout" if script == __file__ else Path(script).stem
    print(f"{label} captures in {out}", flush=True)
    if player:
        from layout_evidence import record_run, receipt_hash
        from layout_player import inventory
        receipt = receipt_hash(exe)
        before = inventory(exe, out / "before.json")
    with tempfile.TemporaryDirectory() as home, (out / "x.log").open("w") as log:
        env = dict(
            HOME=home, PATH=os.environ["PATH"], USER=os.environ["USER"], LANG="C.UTF-8",
            XDG_RUNTIME_DIR=home, XDG_CONFIG_HOME=home, XDG_DATA_HOME=home, XDG_CACHE_HOME=home,
            XDG_STATE_HOME=home, XDG_SESSION_TYPE="x11", TMPDIR=home, LP_NUM_THREADS="4",
            BLOCKLOOM_DATA_DIR=home + "/library", GSETTINGS_BACKEND="memory",
            XAUTHORITY=home + "/x.auth", ALSA_CONFIG_PATH=home + "/asound.conf",
        )
        if player:
            env.update(BLOCKLOOM_TEXT_SCALE=str(scale), WGPU_BACKEND="vulkan", OPENBLAS_NUM_THREADS="1")
        if os.environ.get("BLOCKLOOM_TEST_PLAY"):
            env.update(BLOCKLOOM_TEST_PLAY="1", OMP_THREAD_LIMIT="1", OPENBLAS_NUM_THREADS="1")
        if os.environ.get("BLOCKLOOM_TEST_DETACHED"):
            env.update(BLOCKLOOM_TEST_DETACHED="1")
        if os.environ.get("BLOCKLOOM_TEST_REVISE"):
            env.update(BLOCKLOOM_TEST_REVISE="1")
        if "VK_DRIVER_FILES" in os.environ:
            env["VK_DRIVER_FILES"] = os.environ["VK_DRIVER_FILES"]
        Path(env["ALSA_CONFIG_PATH"]).write_text("pcm.!default { type null }\n")

        def field(data):
            return struct.pack(">H", len(data)) + data

        cookie = field(b"MIT-MAGIC-COOKIE-1") + field(secrets.token_bytes(16))
        Path(env["XAUTHORITY"]).write_bytes(b"\xff\xff" + field(b"") * 2 + cookie)
        server = sp.Popen(
            ["Xvfb", "-displayfd", "1", "-screen", "0", "1280x900x24", "-noreset",
             "-nolisten", "tcp", "-auth", env["XAUTHORITY"]],
            cwd=home, env=env, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=log,
        )
        try:
            env["DISPLAY"] = f":{int(server.stdout.readline())}"
            sp.run(["dbus-run-session", "--", sys.executable, str(Path(script).resolve()),
                    str(exe), "--out", str(out), "--private", str(server.pid),
                    *(["--player", "--scale", str(scale)] if player else [])],
                   check=True, env=env, cwd=home, stdin=sp.DEVNULL)
        finally:
            stop(server)
            if player:
                assert inventory(exe, out / "after.json") == before, "The exported files changed"
    if player:
        record_run(exe, receipt, out, scale)


def session(pid, exe, out, player, scale, exercise_project=None, initial_args=()):
    number = int(os.environ["DISPLAY"].removeprefix(":"))
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.connect(f"/tmp/.X11-unix/X{number}")
        peer = struct.unpack("3i", sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if peer[0] != pid or Path.cwd() != Path.home() or os.environ.get("WAYLAND_DISPLAY"):
            raise RuntimeError("Use a private X server and project library")
    service = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    address = str(service.GetAddress(dbus_interface="org.a11y.Bus"))
    if not address.startswith(f"unix:path={Path.home()}/"):
        raise RuntimeError("Expected a private accessibility bus")
    service.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(False), dbus_interface=PROPS)
    os.environ["AT_SPI_BUS_ADDRESS"] = address
    bus = dbus.bus.BusConnection(address)
    registry = None
    if not bus.name_has_owner("org.a11y.atspi.Registry"):
        paths = ("/usr/lib/at-spi2-registryd", "/usr/libexec/at-spi2-registryd")
        registry = sp.Popen([next(p for p in paths if Path(p).exists())])
    def instance(command, filename, reopen=None):
        with (out / filename).open("w") as log:
            app = sp.Popen(command, stdout=log, stderr=sp.STDOUT)
            try:
                return (exercise_project or exercise)(app, bus, out, player, scale, reopen)
            except Exception:
                capture(out, bus, "failure")
                raise
            finally:
                stop(app)

    try:
        saved = instance([exe, *initial_args], "game.log" if player else "editor.log")
        if saved:
            service.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(False), dbus_interface=PROPS)
            instance([exe, "--project", saved[0]], "reopened.log", saved)
    finally:
        if registry:
            stop(registry)


def accessible(bus, bounds_for=None):
    result = []
    seen = set()

    def visit(service, path):
        if (service, path) in seen or len(seen) > 1000:
            return
        seen.add((service, path))
        obj = bus.get_object(service, path, introspect=False)
        props = dbus.Interface(obj, PROPS)
        node = dbus.Interface(obj, ACCESSIBLE)
        try:
            name = str(props.Get(ACCESSIBLE, "Name", timeout=2))
            focused = bool(node.GetState(timeout=2)[0] & (1 << 12))
            if name or focused:
                result.append(dict(name=name, focused=focused, role=str(node.GetRole(timeout=2))))
            if name == bounds_for:
                component = dbus.Interface(obj, "org.a11y.atspi.Component")
                result[-1]["bounds"] = list(map(int, component.GetExtents(dbus.UInt32(0), timeout=2)))
            for child, branch in node.GetChildren(timeout=2):
                visit(child or service, branch)
        except dbus.DBusException:
            pass  # The control may have been replaced during this frame.

    visit("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root")
    return result


def capture(out, bus, name):
    ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).save(out / f"{name}.png")
    (out / f"{name}.json").write_text(json.dumps(accessible(bus), indent=2) + "\n")
    print(name, flush=True)


def xdo(*args, check=True):
    return sp.run(["xdotool", *map(str, args)], text=True, stdout=sp.PIPE,
                  check=check, timeout=5).stdout.strip()


def exercise(app, bus, out, player, scale, reopen):
    def wait(test, why, seconds=15):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            assert app.poll() is None, "Editor exited"
            value = test()
            if value:
                return value
            time.sleep(.12)
        raise TimeoutError(why)

    windows = wait(lambda: xdo("search", "--onlyvisible", "--pid", app.pid, check=False),
                   "Waiting for Blockloom", 60)
    window = windows.splitlines()[0]
    xdo("windowfocus", "--sync", window)
    # Activate the adapter after the editor has opened its first window.
    status = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    status.Set("org.a11y.Status", "IsEnabled", dbus.Boolean(True), dbus_interface=PROPS)

    if player:
        from layout_player import walk
        walk(app, window, lambda: accessible(bus), xdo, out, scale)
        return

    def key(*keys):
        if app.poll() is not None or xdo("getwindowfocus") != window:
            raise RuntimeError("Blockloom lost keyboard focus")
        xdo("key", "--delay", "70", *keys)
        time.sleep(.1)

    def tab(name, reverse=False):
        visited = []
        for _ in range(34):
            focused = [node["name"] for node in accessible(bus) if node["focused"]]
            if name in focused:
                return
            visited.extend(focused)
            key("shift+Tab" if reverse else "Tab")
        raise AssertionError(f"Could not reach {name} by keyboard. Visited {visited}")

    def press(name, reverse=False):
        tab(name, reverse)
        key("Return")

    def see(text):
        wait(lambda: any(text in n["name"] for n in accessible(bus)), text)

    def files():
        projects = Path(os.environ["BLOCKLOOM_DATA_DIR"]) / "blockloom/projects"
        name = "Bell district" if os.environ.get("BLOCKLOOM_TEST_REVISE") else "Garden path"
        return set(projects.glob(f"{name}*/.blockloom/layout.json"))

    def preview():
        press("Preview", True)
        see("Proposed project passed the layout checks")

    def reopen_dialog():
        key("ctrl+k")
        see("Command palette")
        key("r", "o", "o", "m", "space", "l", "a", "y", "o", "u", "t", "Return")
        see("Check current project")

    if reopen:
        from layout_evidence import project_files
        project, expected = reopen
        see("All projects")
        reopen_dialog()
        press("Check current project")
        see("Current project passed the layout checks")
        see("Winning route without optional rooms: entry to orchard (pick flower 1)")
        assert expected == project_files(project), "Reopening changed the saved project"
        capture(out, bus, "12-reopened")
        return

    see("Room layout")
    press("Room layout")
    see("Flowers needed")
    if os.environ.get("BLOCKLOOM_TEST_REVISE"):
        press("12-room district")
        preview()
        press("Create project", True)
        see("All projects")
        first, = wait(files, "Original district")
        before = first.read_bytes()
        reopen_dialog()
        tab("Flowers needed")
        key("ctrl+a", "3")
        press("Preview", True)
        see("Only 2 of 3 required flowers are reachable")
        capture(out, bus, "01-trapped")
        assert files() == {first} and first.read_bytes() == before
        press("Rules")
        tab("Flowers needed")
        key("ctrl+a", "1")
        preview()
        see("Flowers needed will change from 2 to 1. This updates the objective and 4 blocks.")
        see("Pick 1 flower to open the gates.")
        see("Gate entry to hall checks for 1 flower")
        see("Gate glade to hall checks for 1 flower")
        see("Current project route: entry to rose to lime to rose to entry to hall to bell")
        see("Steps 1, 5")
        see("Steps 1, 3")
        capture(out, bus, "02-early")
        press("Create copy", True)
        wait(lambda: len(files()) == 2, "Published district")
        copy, = files() - {first}
        assert copy.parent.parent.name == "Bell district copy"
        after = copy.read_bytes()
        original = json.loads(before)["record"]
        revised = json.loads(after)["record"]
        assert original["ids"] == revised["ids"] and revised["resolved"]["required"] == 1
        wait(lambda: any(n["name"] == "Blockloom" and n["focused"] for n in accessible(bus)),
             "Return to project")
        key("ctrl+z")
        wait(lambda: json.loads(copy.read_text())["record"] == original, "Restore both conditions")
        key("ctrl+y")
        wait(lambda: copy.read_bytes() == after, "Reapply both conditions")
        assert first.read_bytes() == before
        reopen_dialog()
        press("Check current project")
        see("Current project passed the layout checks")
        see("Winning route without optional rooms: entry to rose (pick flower 1) to entry to hall")
        index = json.loads((first.parents[3] / "projects.json").read_text())
        assert {Path(p["path"]) for p in index["projects"]} == {first.parents[1], copy.parents[1]}
        assert not set(first.parents[2].glob(".layout-*"))
        capture(out, bus, "03-rechecked")
        return
    if os.environ.get("BLOCKLOOM_TEST_DETACHED"):
        preview()
        press("Create project", True)
        see("All projects")
        original, = wait(files, "First approved project")
        path = next((original.parent.parent / "assets/scenes").glob("*.blockscene"))

        def position():
            actor = next(a for a in json.loads(path.read_text())["actors"] if a["name"] == "Player")
            place = next(c for c in actor["components"] if c["component"] == "Place")
            return place["placement"]["position"][0]

        def click(name, target):
            # GPUI's X11 adapter returns component bounds relative to the client.
            def bounds():
                return next((n.get("bounds") for n in accessible(bus, name) if n["name"] == name), None)

            x, y, w, h = wait(bounds, name)
            xdo("mousemove", "--window", target, x + w // 2, y + h // 2)
            xdo("click", 1)
            time.sleep(.4)

        def focus(target):
            xdo("windowraise", target)
            xdo("windowfocus", "--sync", target)
            wait(lambda: xdo("getwindowfocus") == target, "Window focus")

        def inspector():
            visible = xdo("search", "--onlyvisible", "--pid", app.pid, check=False).splitlines()
            return next((w for w in visible if w != window), None)

        click("Detach panel", window)
        detached = wait(inspector, "Detached Inspector")
        focus(detached)
        click("Position (px) X", detached)
        xdo("key", "--delay", 80, "ctrl+a", "2", "7")
        capture(out, bus, "01-pending")
        focus(window)
        reopen_dialog()
        wait(lambda: position() == 27, "Commit the detached field before review")
        focus(detached)
        xdo("key", "--delay", 80, "ctrl+a", "3", "4", "Return")
        capture(out, bus, "02-blocked")
        focus(window)
        press("Check current project")
        see("Wrong spawn")
        capture(out, bus, "03-rejected")
        assert position() == 27 and files() == {original}
        press("Cancel", True)
        key("ctrl+z")
        wait(lambda: position() == 0, "Undo the original edit")
        return

    capture(out, bus, "01-rules")
    tab("Flowers needed")
    key("ctrl+a", "2")
    press("Preview", True)
    see("Only 1 flower")
    capture(out, bus, "02-rejected")
    assert not files()

    press("Rules")
    press("12-room district")
    preview()
    capture(out, bus, "02-district")
    press("Rules")
    press("4-room garden")
    press("Preview", True)
    see("Only 1 flower")
    press("Rules")
    tab("Flowers needed")
    key("ctrl+a", "1")
    preview()
    press("Cancel", True)
    assert not files()

    press("Room layout")
    see("Flowers needed")
    press("Arrange unpinned rooms")
    press("Terrain limit")
    see("Minimum level")
    press("Rooms", True)
    see("Pinned")
    capture(out, bus, "03-rooms")
    preview()
    press("Try another seed", True)
    see("Proposed project passed the layout checks")
    see("Winning route without optional rooms")
    see("Reachable before unlocking")
    see("Required keyboard controls checked: 8 movement keys")
    see("Required text cues at startup: Pick 1 flower to open the gate.")
    see("safety margin on each side")
    see("Create and open a new local project")
    see("H in this room")
    see("File fingerprint")
    see("Proposed, seed 2")
    capture(out, bus, "04-alternative")
    press("Review previous seed")
    see("Proposed, seed 1")
    assert not files()
    press("Review previous seed")
    see("Proposed, seed 2")
    assert not files()
    press("Create project", True)
    see("All projects")
    wait(files, "First approved project")
    original, = files()
    before = original.read_bytes()
    record = json.loads(before)["record"]
    assert record["spec"]["seed"] == 2
    assert record["spec"]["arrange"] and not record["resolved"]["arrange"]
    assert record["spec"]["intent"]["site"] == {"scale": 3, "minimum": 25}

    def saved_player(recipe):
        path, = (recipe.parent.parent / "assets/scenes").glob("*.blockscene")
        actors = json.loads(path.read_text())["actors"]
        return next(a for a in actors if a["id"] == record["ids"]["player"])

    # Use the ordinary rename dialog and confirm the actor survives the copy and history.
    scout = saved_player(original)
    assert scout["name"] == "Player" and scout["strands"]
    see("Rename Player")
    key("ctrl+k")
    see("Command palette")
    key("r", "e", "n", "a", "m", "e", "space", "a", "c", "t", "o", "r", "Return")
    tab("Name")
    key("ctrl+a", "shift+s", "c", "o", "u", "t", "Return")
    see("Rename Scout")
    key("ctrl+s")
    scout["name"] = "Scout"
    wait(lambda: saved_player(original) == scout, "Save ordinary rename without rewriting blocks")
    capture(out, bus, "04-inspector")

    reopen_dialog()
    press("Check current project")
    see("Current project passed the layout checks")
    capture(out, bus, "05-checked")
    press("Rooms")
    tab("Pinned")
    press("Previous", True)
    orchard = next(r for r in record["resolved"]["rooms"] if r["id"] == "orchard")
    style = "Garden" if orchard["style"] == "stone" else "Stone"
    press(style)
    press("Rules", True)
    tab("Seed")
    key("ctrl+a", "1")
    press("Arrange unpinned rooms")
    preview()
    see("This copy replaces 2 wall sections. Review the removed and added walls below.")
    capture(out, bus, "06-copy")
    key("Next")
    capture(out, bus, "06-moves")
    press("Create copy", True)
    wait(lambda: len(files()) == 2, "Approved copy")
    clone, = files() - {original}
    result = json.loads(clone.read_text())["record"]
    assert original.read_bytes() == before
    assert result["resolved"]["revision"] == 2
    retired = set(record["ids"]) - set(result["ids"])
    assert retired == {"room/orchard/north-1", "room/gallery/south-1"}
    for role in set(record["ids"]) & set(result["ids"]):
        assert result["ids"][role] == record["ids"][role], role
    assert set(result["ids"].values()).isdisjoint(record["ids"][k] for k in retired)
    assert record["spec"]["rooms"] != result["spec"]["rooms"]
    assert saved_player(original) == saved_player(clone) == scout
    changed = next(r for r in result["resolved"]["rooms"] if r["id"] == "orchard")
    assert orchard["cell"] == [0, -1] and changed["cell"] == [0, 1]
    assert changed["style"] == style.lower()
    wait(lambda: any(n["name"] == "Blockloom" and n["focused"] for n in accessible(bus)),
         "Focus did not return to the editor")
    capture(out, bus, "07-created")
    accepted = clone.read_bytes()
    key("ctrl+z")
    wait(lambda: json.loads(clone.read_text())["record"]["resolved"]["revision"] == 1, "Undo")
    assert saved_player(clone) == scout
    key("ctrl+y")
    wait(lambda: clone.read_bytes() == accepted, "Redo")
    assert saved_player(original) == saved_player(clone) == scout
    key("ctrl+s")
    if os.environ.get("BLOCKLOOM_TEST_PLAY"):
        from layout_player import walk_editor
        key("F5")
        walk_editor(app, window, xdo, out, changed["cell"])
        key("shift+F5")
        wait(lambda: any(n["name"] == "Play" for n in accessible(bus)), "Stop Play")
        capture(out, bus, "11-stop")
        assert clone.read_bytes() == accepted and original.read_bytes() == before
        from layout_evidence import project_files
        project = clone.parent.parent
        expected = project_files(project)
        key("ctrl+k")
        see("Command palette")
        key("a", "l", "l", "space", "p", "r", "o", "j", "e", "c", "t", "s", "Return")
        see("Room layout")
        assert saved_player(clone) == scout and project_files(project) == expected
        return project, expected


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Checks disabled: run Python without optimization")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--player", action="store_true", help="walk a trusted Mint Garden or Bell district Linux export")
    parser.add_argument("--scale", type=int, choices=(1, 2), default=1, help="player text scale")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--private", type=int, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.private:
        session(args.private, args.executable, args.out, args.player, args.scale)
    else:
        if args.out:
            args.out.mkdir(mode=0o700)
        target = args.out or Path(tempfile.mkdtemp(prefix="room-layout-"))
        launch(args.executable.resolve(strict=True), target.resolve(), args.player, args.scale)

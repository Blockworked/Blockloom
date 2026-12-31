#!/usr/bin/env python3
"""Author a game with mouse and keyboard only. All project and family reads are assertions."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import zipfile
from PIL import Image
from Xlib import X, display, protocol


def wait(check, label, timeout=20):
    deadline = time.monotonic() + timeout
    while True:
        result = check()
        if result:
            return result
        if time.monotonic() >= deadline:
            raise AssertionError("Timed out waiting for " + label)
        time.sleep(.12)


def x(*args):
    return subprocess.check_output(["xdotool", *map(str, args)], text=True).strip()


def click(xpos, ypos, delay=.15):
    x("mousemove", xpos, ypos, "click", 1)
    time.sleep(delay)


def key(*keys, delay=.35):
    for k in keys:
        x("key", k)
        time.sleep(delay)


def type_in(text):
    x("key", "ctrl+a", "type", "--delay", 21, "--", text)


def edit(xpos, ypos, value):
    click(xpos, ypos, .095)
    type_in(value)
    key("Return", delay=.16)


def drag(x1, y1, x2, y2):
    args = ["mousemove", x1, y1, "mousedown", 1, "sleep", .12]
    for i in range(1, 19):
        args.extend(["mousemove", round(x1 + (x2 - x1) * i / 18),
                     round(y1 + (y2 - y1) * i / 18), "sleep", .024])
    x(*args, "sleep", .12, "mouseup", 1, "sleep", .35)


def window(title):
    found = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", title],
                           text=True, capture_output=True)
    return found.stdout.splitlines()


def focus(title, width, height):
    win, = wait(lambda: window(title), title + " window", 60)
    x("windowfocus", win, "windowmove", win, 0, 0, "windowsize", win, width, height)
    time.sleep(1.8)
    return win


def close_window(win):
    # Xvfb has no window manager to deliver its Close button.
    server = display.Display()
    target = server.create_resource_object("window", int(win))
    target.send_event(protocol.event.ClientMessage(
        window=target, client_type=server.intern_atom("WM_PROTOCOLS"),
        data=(32, [server.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0])))
    server.sync()
    server.close()


def book(path):
    data = path.read_bytes()
    assert hashlib.sha256(data[32:]).digest() == data[:32]
    return json.loads(data[32:])


# These are Inspector inputs. A circle uses a radius in place of width and height.
SHAPES = [
    ("Sky", 0, 5, "15233C", 1040, 400),
    ("Moon", 278, 118, "FFF1CDCC", 39),
    ("Crescent", 261, 129, "15233C", 36),
    ("Haze", 0, -32, "223958", 1040, 107),
    ("Horizon", 0, -61, "365474", 1040, 58),
    ("Starboard", 409, 144, "FBE9B6", 3),
    ("North", -345, 163, "FBDEAE", 3),
    ("West", -423, 65, "ACCEE0", 2),
    ("High", 61, 173, "ACCEE0", 2),
    ("Low", 139, 55, "FBE9B6", 3),
    ("Twin", 159, 67, "ACCEE0", 2),
    ("Dawn", 38, 14, "BFDFE9", 2),
    ("Cloud", 399, 47, "253F60", 145, 7),
    ("Wisp", 462, 60, "253F60", 61, 5),
    ("Cape", -412, -71, "263E5B", 126),
    ("Headland", -277, -89, "263E5B", 90),
    ("Island", 462, -117, "263E5B", 113),
    ("Water", 0, -138, "113352", 1040, 114),
    ("Tide", 0, -83, "477693", 1040, 4),
    ("Swell", 0, -172, "0D2845", 1040, 46),
    ("Horizon light", 280, -90, "B0C9D2", 95, 3),
    ("Gleam", 302, -100, "81A8BC", 58, 3),
    ("Ripple", 248, -114, "5890A7", 69, 3),
    ("Undertow", 287, -122, "477693", 114, 3),
    ("Ebb", 324, -140, "477693", 57, 3),
    ("Surf", 110, -142, "477693", 96, 3),
    ("Wave", 437, -171, "225370", 105, 3),
    ("Boat", 140, -111, "091E33", 70, 15),
    ("Cabin", 149, -94, "D07A51", 31, 19),
    ("Porthole", 144, -94, "FFE2A1", 9, 8),
    ("Mast", 129, -77, "091E33", 4, 53),
    ("Pennant", 118, -55, "E77654", 22, 9),
    ("Cliff", -395, -357, "0A1A2F", 320),
    ("Point", -148, -229, "0A1A2F", 141),
    ("Rock", -12, -191, "0A1A2F", 43),
    ("Quay", -184, -139, "0A1A2F", 247, 78),
    ("Ledge", -144, -106, "3F6073", 176, 15),
    ("Foundation", -144, -91, "091E33", 138, 19),
    ("Base", -144, -61, "F6E5CC", 109, 43),
    ("Band one", -144, -21, "D75F48", 101, 38),
    ("Tower", -144, 16, "F6E5CC", 93, 36),
    ("Band two", -144, 50, "D75F48", 85, 32),
    ("Crown", -144, 77, "F6E5CC", 77, 22),
    ("Door arch", -144, -58, "17314A", 12),
    ("Door", -144, -71, "17314A", 24, 23),
    ("Window", -144, 15, "193453", 13, 21),
    ("Gallery", -144, 88, "091E33", 125, 12),
    ("Railing", -144, 107, "091E33", 119, 5),
    ("Left post", -201, 99, "091E33", 5, 21),
    ("Right post", -87, 99, "091E33", 5, 21),
    ("Dome", -144, 138, "DB694B", 34),
    ("Finial", -144, 178, "F1BB73", 4, 14),
    ("Lantern room", -144, 117, "091E33", 69, 51),
    ("Glass", -144, 117, "28445A", 54, 39),
    ("Roof", -144, 143, "091E33", 95, 9),
    ("Lamp", -144, 117, "14253B", 16),
    ("Beam", 201, 117, "FFE1843D", 636, 35),
    ("Halo", -144, 117, "FFE18459", 33),
    ("Signal", -144, 117, "FFDD73", 17),
]

HIDDEN = {"Beam", "Halo", "Signal"}
QUESTION = "Keeper: Did you see a light?"
CHOICE = "I saw the signal"
ANSWER = "Keeper: Send the pilot boat."


class Studio:
    def __init__(self, editor, home, evidence):
        if ("xvfb-run." not in os.environ.get("XAUTHORITY", "") or not home.is_absolute()
                or os.environ.get("HOME") != str(home)
                or os.environ.get("BLOCKLOOM_DATA_DIR") != str(home)
                or os.environ.get("BLOCKLOOM_HUB_DIR") != str(home / "hub")
                or not home.name.startswith("loom-scene-")):
            raise RuntimeError("Use the private Studio launcher")
        self.home = home
        self.editor = editor
        self.evidence = evidence
        self.folder = home / "blockloom/projects/Lighthouse"
        self.index = self.folder / "project.blockloom"
        self.scene = self.folder / "assets/scenes/Scene 1.blockscene"

    def photo(self, name, win=None):
        time.sleep(.4)
        output = self.evidence / (name + ".png")
        subprocess.run(["import", "-window", win or self.win, output], check=True)
        return output

    def launch(self, *args):
        self.child = subprocess.Popen([self.editor, *args])
        self.win = focus("^Blockloom$", 1280, 960)
        print(f"Studio pid {self.child.pid}", flush=True)

    def close(self):
        close_window(self.win)
        assert self.child.wait(timeout=20) == 0
        assert not (self.folder / ".blockloom/lock.json").exists()

    def actors(self):
        return json.loads(self.scene.read_text())["actors"]

    def grants(self):
        systems = json.loads(self.index.read_text()).get("systems")
        return systems.get("checkpoint") if isinstance(systems, dict) else None

    def new(self):
        assert not (self.home / "blockloom").exists()
        self.launch("--new-project")
        type_in("Lighthouse")
        click(431, 495)  # 2D
        click(443, 591)  # Empty
        self.photo("01-empty")
        click(839, 764, 1.5)
        wait(self.scene.is_file, "Studio's first save")
        assert [a["name"] for a in self.actors()] == ["Player", "Ground"]
        self.photo("02-starter")
        for count in [1, 0]:
            click(190, 216)  # More actions on first actor
            click(245, 387)  # Delete
            click(781, 526, .55)  # Confirm
            wait(lambda: len(self.actors()) == count, "remove starter actor")
        key("ctrl+s")
        print("Studio > New > Empty 2D. Removed Player and Ground.", flush=True)

    def enable(self):
        key("ctrl+s", delay=.6)
        before = self.scene.read_bytes()
        click(414, 27)
        click(485, 75)
        click(315, 319)
        click(652, 375)
        self.photo("03-opt-in")
        click(985, 754, .8)
        policy = {"scenario": "Scene", "archive": True, "import": True,
                  "travel": False, "export_archive": False}
        wait(lambda: self.grants() == policy, "checkpoint opt-in")
        assert self.scene.read_bytes() == before
        print("Enabled forks without changing scene bytes.", flush=True)

    def draw(self, start=0, stop=None):
        for index, row in enumerate(SHAPES[start:stop], start):
            name, left, top, color, *size = row
            click(193, 141)
            click(162, 214 if len(size) == 1 else 181, .32)
            wait(lambda: len(self.actors()) == index + 1, "new actor selected")
            time.sleep(.2)
            edit(1185, 141, name)
            if left:
                edit(1120, 214, left)
            if top:
                edit(1220, 214, top)
            for offset, value in enumerate(size):
                edit(1130, 459 + offset * 35, value)
            edit(1160, 422, "#" + color)
            if name in HIDDEN:
                click(1210, 143)
            key("ctrl+s", delay=.1)

            def saved():
                actors = self.actors()
                if len(actors) != index + 1 or actors[-1]["name"] != name:
                    return False
                place, look, render = actors[-1]["components"]
                shape = look["visual"]
                return (shape["color"].upper() == "#" + color
                        and shape.get("size", [shape.get("radius")]) == size
                        and place["placement"]["position"] == [left, top, 0]
                        and render["visible"] == (name not in HIDDEN))

            wait(saved, "Inspector values for " + name)
            print(f"{index + 1:2d}/{len(SHAPES)}  {row}", flush=True)
            if name in HIDDEN:
                self.blocks(name)
        self.photo("04-inspector")

    def blocks(self, name):
        def strands():
            actor, = [a for a in self.actors() if a["name"] == name]
            return [[ins["kind"] for ins in s["instructions"]] for s in actor["strands"]]

        def hat(y, letter):
            drag(350, 195, 614, y)
            if letter != "r":
                click(664, y)
                click(746, y + 80)  # Record a key
                key(letter, delay=.65)

        hat(152, "l")
        drag(419, 262, 683, 202)  # Show myself
        key("ctrl+s")
        wait(lambda: len(strands()) == 1 and len(strands()[0]) == 2, name + " show binding")
        assert strands()[0] == [{"type": "WhenKeyPressed", "key": "l"},
                                {"type": "SetVisible", "visible": True}]
        if name != "Signal":
            return
        hat(311, "q")
        drag(337, 424, 601, 361)
        edit(650, 361, QUESTION)
        hat(471, "r")
        drag(347, 490, 611, 521)
        edit(640, 554, ANSWER)
        edit(804, 520, CHOICE)
        key("ctrl+s")
        wait(lambda: len(strands()) == 3 and CHOICE in str(strands()), "dialogue blocks")
        _, ask, reply = strands()
        assert ask[0]["key"] == "q" and ask[1]["type"] == "Say"
        assert ask[1]["text"]["value"] == QUESTION
        assert reply[0]["key"] == "r" and reply[1]["verb"] == "checkpoint_reply"
        assert [arg["value"] for arg in reply[1]["args"]] == ["visible", CHOICE, ANSWER]
        self.photo("05-dialogue-blocks")
        print("Connected L to show all three shapes, Q to ask, R to select a recorded reply.", flush=True)

    def permission(self, allow_build):
        before = self.scene.read_bytes()
        click(536, 68)
        if allow_build:
            click(655, 450)  # Archive in builds
        else:
            click(655, 370)  # View the archive, also revokes import and export
        self.photo("grants" if allow_build else "revoked")
        click(987, 753, .75)
        wait(lambda: all(self.grants()[k] == allow_build
                         for k in ["archive", "import", "export_archive"]), "permission change")
        assert self.scene.read_bytes() == before

    def build(self, granted):
        def archives():
            return {p for p in (self.home / "blockloom/builds").glob("*/*.zip")
                    if not p.parent.name.startswith(".")}

        before = archives()
        click(1151, 24, .55)
        click(850, 770)
        archive, = wait(lambda: archives() - before, "published desktop export", 300)
        time.sleep(.6)
        self.photo("build-granted" if granted else "build-denied")
        click(750, 769, .5)
        print("Studio Build wrote", archive, flush=True)
        return archive

    def unpack(self, archive, granted, output):
        with zipfile.ZipFile(archive) as game:
            assert game.testzip() is None
            assert not any(n.endswith((".rs", ".blockscene", ".blockloom", "/heads", "/family"))
                           or "/saves/" in n or "/checkpoints/" in n for n in game.namelist())
            package, = [n for n in game.namelist() if n.endswith("/game/game.pack")]
            text = game.read(package).decode()
            recipe = json.loads(text)["project"]
            assert recipe["id"] == json.loads(self.index.read_text())["id"]
            assert recipe["systems"]["checkpoint"] == self.grants()
            assert QUESTION in text
            for phrase in [CHOICE, ANSWER]:
                assert (phrase in text) == granted
            for entry in game.infolist():
                assert (output / entry.filename).resolve().is_relative_to(output)
                path = Path(game.extract(entry, output))
                if entry.external_attr >> 16 & 0o111:
                    path.chmod(0o755)
        exe = (output / package).parents[1] / "Lighthouse"
        assert os.access(exe, os.X_OK) and os.access(exe.with_name(".blockloom-player"), os.X_OK)
        return exe


TITLE = "Lighthouse - Checkpoint forks"


class Play:
    def __init__(self, studio, program=None):
        self.studio = studio
        self.program = program
        self.mode = "player" if program else "preview"
        project = json.loads(studio.index.read_text())
        self.root = studio.home / "blockloom/checkpoints" / project["id"] / self.mode
        self.ids = {a["name"]: a["id"] for a in studio.actors()}
        assert len(self.ids) == len(SHAPES)

    def start(self):
        assert not window(TITLE)
        if self.program:
            self.child = subprocess.Popen([self.program])
        else:
            x("windowfocus", self.studio.win)
            click(1234, 26)
        self.win = focus(TITLE, 1040, 640)
        self.path, = self.root.glob("*/heads")
        print(f"{self.mode} pid {x('getwindowpid', self.win)}  {self.path}", flush=True)

    def finish(self):
        key("Escape")
        wait(lambda: not window(TITLE), "Play exit")
        if self.program:
            assert self.child.wait(timeout=20) == 0
        else:
            x("windowfocus", self.studio.win)
            time.sleep(.8)

    def state(self):
        return book(self.path)

    def accept(self, *commands):
        revision = self.state()["ticket"]["revision"]
        key(*commands)
        wait(lambda: self.state()["ticket"]["revision"] == revision + 1, str(commands))

    def refuse(self, *commands):
        before = self.path.read_bytes()
        key(*commands)
        assert window(TITLE) and self.path.read_bytes() == before

    def picture(self, name, lit, choice=False, answer=False):
        photo = self.studio.photo(self.mode + "-" + name, self.win)
        with Image.open(photo) as picture:
            assert picture.size == (1040, 640)
            rgb = picture.convert("RGB")
            red, green, blue = rgb.getpixel((375, 203))
            assert (red > 200 and green > 170 and blue < 155) if lit else (red < 45 and green < 65)
            assert (rgb.getpixel((600, 203))[0] > 85) == lit
        actual = subprocess.check_output(["tesseract", photo, "stdout", "--psm", "6"],
                                         text=True, timeout=20)
        words = "".join(actual.lower().split())
        assert ("sawthesignal" in words) == choice, (photo, actual)
        assert ("sendthepilotboat" in words) == answer, (photo, actual)
        return words

    def check(self, selected):
        family = self.state()
        assert family["selected"] == selected
        for i, branch in enumerate(family["branches"], 1):
            live = branch["status"]["Live"]
            assert branch["id"] == i
            assert live["state"]["version"] == self.path.parent.name
            assert live["state"]["looks"].keys() == set(self.ids.values())
            for name in HIDDEN:
                assert live["state"]["looks"][self.ids[name]]["visible"] == (i == 2)
            if i != 1:
                assert branch["origin"]["Fork"] == {"branch": 1, "turn": 0}
        return family["branches"]

    def story(self):
        self.start()
        assert self.state()["ticket"]["revision"] == 0
        self.accept("s")
        parent, = self.check(1)
        self.accept("f", "Return")
        self.accept("l")
        self.accept("s")
        self.refuse("r")  # A visible lamp is not an observation.
        self.picture("01-lit", True)
        _, lit = self.check(2)
        self.accept("Tab")
        self.accept("f", "Return")
        self.accept("q")
        self.picture("02-question", False)
        self.refuse("r")
        self.picture("03-locked", False)
        self.accepted_source = lit["checkpoints"][0]["record"]
        before = self.check(3)
        self.refuse("h", "h")
        self.picture("04-recording", True)
        self.refuse("l", "q", "r", "s")
        self.accept("i")
        _, _, recipient = self.check(3)
        live = recipient["status"]["Live"]
        assert live["state"] == before[2]["status"]["Live"]["state"]
        assert live["note"]["source"] == self.accepted_source
        assert live["note"]["recipient"] == {"branch": 3, "turn": 2}
        assert live["note"]["id"] != self.accepted_source["id"]
        self.picture("05-choice", False, choice=True)
        self.accept("r")
        self.branches = self.check(3)
        assert self.branches[:2] == [parent, lit]
        assert self.branches[2]["status"]["Live"]["state"]["line"] == "r"
        self.picture("06-answer", False, choice=True, answer=True)
        self.finish()
        for n in (1, 2):
            expected = self.path.read_bytes()
            if not self.program:
                self.studio.close()
                self.studio.launch("--project", self.studio.folder)
            self.start()
            assert self.path.read_bytes() == expected
            self.picture(f"07-reopen-{n}", False, choice=True, answer=True)
            for branch in [1, 2, 3]:
                self.accept("Tab")
                assert self.check(branch) == self.branches
                self.picture(f"08-reopen-{n}-branch-{branch}", branch == 2, branch == 3, branch == 3)
            self.finish()
            print(self.mode, "cold open", n, "preserved three heads, source and note", flush=True)

    def deny(self, expected):
        self.start()
        assert self.path.read_bytes() == expected
        self.picture("09-revoked", False)
        for action in ["h", "i", "r"]:
            self.refuse(action)
            self.picture("10-denied-" + action, False)
        self.finish()
        assert self.path.read_bytes() == expected

    def report(self, step=None):
        cmd = [self.program, "--batch"]
        if step:
            cmd.append(step)
        run = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
        assert "panicked" not in run.stderr
        if step:
            assert run.returncode != 0
            for text in [CHOICE, ANSWER]:
                assert text not in run.stdout + run.stderr
            return
        assert not run.returncode, run.stderr
        return json.loads(run.stdout)


def exercise(studio):
    studio.new()
    studio.enable()
    studio.draw()
    preview = Play(studio)
    preview.story()
    preview_before = preview.path.read_bytes()
    studio.permission(True)
    with tempfile.TemporaryDirectory(dir=studio.home) as tmp:
        program = studio.unpack(studio.build(True), True, Path(tmp))
        export = Play(studio, program)
        export.story()
        saved = export.report()
        assert saved["room"]["dialogue"] == ANSWER
        assert saved["room"]["choices"] == {"r": CHOICE}
        assert saved["observation"]["source"] == export.accepted_source
        assert export.state()["ticket"]["family"] != preview.state()["ticket"]["family"]
        assert export.path.parent.name == preview.path.parent.name
        player_before = export.path.read_bytes()
        assert preview.path.read_bytes() == preview_before
    studio.permission(False)
    preview.deny(preview_before)
    with tempfile.TemporaryDirectory(dir=studio.home) as tmp:
        program = studio.unpack(studio.build(False), False, Path(tmp))
        denied = Play(studio, program)
        denied.deny(player_before)
        assert denied.path == export.path
        report = denied.report()
        assert report["observation"] is None and report["archive"] is None
        for surface in ["room", "display"]:
            assert report[surface]["dialogue"] is None and report[surface]["choices"] == {}
        for command in ["archive", "import", "evidence", "key=r"]:
            denied.report(command)
        assert denied.path.read_bytes() == player_before
        assert preview.path.read_bytes() == preview_before
        print("Revoked Play and standalone both hid a previously selected reply. No family changed.", flush=True)
    studio.close()


def launch(editor, home):
    print("Private Studio and screenshots in", home, flush=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOCKLOOM_")}
    for name in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "SESSION_MANAGER",
                 "DBUS_SESSION_BUS_ADDRESS", "KDE_FULL_SESSION", "XDG_CURRENT_DESKTOP"]:
        env.pop(name, None)
    env.update(HOME=str(home), BLOCKLOOM_DATA_DIR=str(home), BLOCKLOOM_HUB_DIR=str(home / "hub"),
               XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"),
               XDG_RUNTIME_DIR=str(home), XDG_SESSION_TYPE="x11",
               XDG_CONFIG_HOME=str(home / "config"), XDG_CACHE_HOME=str(home / "cache"),
               GPUI_ALLOW_SOFTWARE_GPU="1", LP_NUM_THREADS="3")
    subprocess.run(["xvfb-run", "-a", "--server-args=-screen 0 1280x960x24",
                    "dbus-run-session", "--", sys.executable, "-u", Path(__file__).resolve(),
                    "--private", editor, home], env=env, check=True, timeout=2000)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--private":
        home = Path(sys.argv[3])
        studio = Studio(Path(sys.argv[2]), home, home / "evidence")
        studio.evidence.mkdir()
        try:
            exercise(studio)
        except Exception:
            studio.photo("unexpected", "root")
            raise
    else:
        keep = "--keep" in sys.argv
        args = [s for s in sys.argv[1:] if s != "--keep"]
        if len(args) > 1:
            raise SystemExit("Usage: test-checkpoint-scene.py [path/to/blockloom] [--keep]")
        editor = Path(args[0] if args else "target/debug/blockloom").resolve()
        if keep:
            launch(editor, Path(tempfile.mkdtemp(prefix="loom-scene-")).resolve())
        else:
            with tempfile.TemporaryDirectory(prefix="loom-scene-") as scratch:
                launch(editor, Path(scratch).resolve())

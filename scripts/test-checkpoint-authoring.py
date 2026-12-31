#!/usr/bin/env python3
"""Linux Play, Stop and local Build smoke test. Always starts its own X server."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import zipfile


def until(predicate, label, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = predicate()
        if result:
            return result
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {label}")


def book(path):
    raw = path.read_bytes()
    assert hashlib.sha256(raw[32:]).digest() == raw[:32]
    return json.loads(raw[32:])


def window():
    result = subprocess.run(
        ["xdotool", "search", "--onlyvisible", "--name", "Checkpoint forks"],
        text=True, capture_output=True, check=False,
    )
    return result.stdout.splitlines()


def focus():
    win, = until(window, "private Play window")
    subprocess.run(["xdotool", "windowfocus", "--sync", win], check=True)
    time.sleep(1.5)


def press(*keys):
    for key in keys:
        subprocess.run(["xdotool", "key", key], check=True)
        time.sleep(0.4)


def accepted(path, revision, key):
    press(key)
    until(lambda: path.is_file() and book(path)["ticket"]["revision"] == revision,
          f"{key} at revision {revision}")


def check_hud(name, *phrases):
    # Opt in to OCR when ImageMagick and Tesseract are available on the test host.
    output = os.environ.get("LOOM_HUD_EVIDENCE")
    if not output:
        return
    win, = window()
    path = Path(output) / (name + ".png")
    subprocess.run(["import", "-window", win, path], check=True)
    text = subprocess.check_output(["tesseract", path, "stdout", "--psm", "6"],
                                   text=True, timeout=15)
    for phrase in phrases:
        assert phrase in " ".join(text.lower().split()), (name, phrase, text)


def bridge_window(player, root):
    heads = root / "blockloom/checkpoints/bridge/heads"

    def start(*options):
        return subprocess.Popen([player, "--checkpoint-bridge", *options])

    def stop(child):
        if child.poll() is None:
            child.kill()
            child.wait(timeout=10)

    def check(selected, revision):
        until(lambda: heads.is_file() and book(heads)["ticket"]["revision"] == revision,
              f"bridge revision {revision}")
        snapshot = book(heads)
        assert snapshot["selected"] == selected
        return snapshot["branches"]

    child = start("--new")
    try:
        focus()
        accepted(heads, 1, "s")
        parent, = check(1, 1)
        press("f")
        accepted(heads, 2, "Return")
        accepted(heads, 3, "x")
        assert check(2, 3)[0] == parent
        accepted(heads, 4, "Tab")
        press("f")
        accepted(heads, 5, "Return")
        for revision in range(6, 10):
            accepted(heads, revision, "Right")
        branches = check(3, 9)
        assert branches[0] == parent
        a, b = [branch["status"]["Live"]["state"] for branch in branches[1:]]
        assert (a["broken"], a["cart"], a["coins"]) == (True, -5, 1)
        assert (b["broken"], b["cart"], b["coins"]) == (False, 4, 3)
        contender = subprocess.run([player, "--checkpoint-bridge", "--batch", "save"],
                                   capture_output=True, text=True, timeout=10)
        assert contender.returncode != 0 and "family busy" in contender.stderr
        press("Escape")
        assert child.wait(timeout=10) == 0
    finally:
        stop(child)
    revision = 9
    for _ in range(2):
        child = start()
        try:
            focus()
            assert check(3, revision) == branches
            for selected in [1, 2, 3] * 2:
                press("Tab")
                revision += 1
                assert check(selected, revision) == branches
            press("Escape")
            assert child.wait(timeout=10) == 0
        finally:
            stop(child)
    print("Bridge keys, concurrent writer refusal and two more window launches preserved every branch.")
    before = heads.read_bytes()
    child = start()
    try:
        focus()
        check_hud("unbound", "press t to set up travel")
        press("t")
        check_hud("before-bind", "permanently disables forks", "switching and deletion",
                  "enter binds", "esc cancels", "only way to change branches")
        assert heads.read_bytes() == before
        press("Escape")
        check_hud("after-decline", "press t to set up travel")
        assert window() and heads.read_bytes() == before
        press("t")
        accepted(heads, revision + 1, "Return")
        assert check(3, revision + 1) == branches
        bound = heads.read_bytes()
        assert book(heads)["custody"]["issued"]["point"]["branch"] == 3
        # The current head has no bookmark. The permanent restriction still takes priority.
        press("f")
        check_hud("after-bind", "courier permanently bound", "no forks", "use t to travel")
        assert heads.read_bytes() == bound
        press("Escape")
        assert child.wait(timeout=10) == 0
    finally:
        stop(child)
    for command in ["fork=late", "switch=1", "delete=1"]:
        result = subprocess.run([player, "--checkpoint-bridge", "--batch", command],
                                capture_output=True, text=True, timeout=15)
        assert result.returncode and "Courier permanently bound" in result.stderr, result
        assert heads.read_bytes() == bound
    print("Declining binding kept every byte. Bound forks, switches and deletion refused after restart.")


def drive(shell, root):
    def command(name, /, **args):
        shell.stdin.write(name + " " + json.dumps(args) + "\n")
        shell.stdin.flush()
        for line in shell.stdout:
            if not line.startswith("{"):
                continue
            row = json.loads(line)
            assert row["ok"], (name, row["error"])
            return row
        raise AssertionError(f"Shell stopped during {name}")

    policy = {"scenario":"Supply", "archive":True, "import":True, "travel":True, "export_archive":False}
    state = command("create-checkpoint-project", name="Mill run", location=str(root), spec=policy)["state"]
    folder = Path(state["project_path"])
    assert folder.is_relative_to(root)
    scene = next((folder / "assets/scenes").glob("*.blockscene"))
    controls, = json.loads(scene.read_text())["actors"]
    fork = next(s for s in controls["strands"] if s["id"] == "checkpoint-w")
    hat = fork["instructions"][0]
    assert hat["kind"]["key"] == "w"
    hat["kind"]["key"] = "b"
    command("select-actor", actorId=controls["id"])
    command("edit-instruction", strandId=fork["id"], path=[{"index": 0}], instruction=hat)
    command("save-project")
    command("create-system", id="controls")
    script = folder / "assets/scripts/controls.rs"
    assert 'key == "j"' in script.read_text()
    script.write_text(script.read_text().replace(
        'if key == "j" { game.checkpoint_command("save"); }',
        'if key == "j" { game.checkpoint_command("advance"); }\n'
        '        if key == "w" { game.checkpoint_command("advance"); }\n'
        '        if key == "k" { game.checkpoint_command("save"); }\n'
        '        if key == "m" { game.checkpoint_decision("cart_delivered", "left", "advance"); }',
    ))
    command("close-project")
    command("open-project", path=str(folder))
    family = root / "blockloom/checkpoints" / state["project"]["id"]
    preview = family / "preview/heads"
    command("run-project")
    focus()
    # Remapping the W block to B frees W for the Rust handler.
    for revision, key in enumerate(["j", "w", "k", "b", "j", "x"], start=1):
        accepted(preview, revision, key)
    stored = book(preview)
    assert stored["branches"][0]["status"]["Live"]["state"]["supply"]["tick"] == 2
    broken = stored["branches"][1]["status"]["Live"]["state"]
    assert broken["broken"] and broken["supply"]["stock"] == 2
    press("v", "h", "Right", "v")
    assert book(preview) == stored
    accepted(preview, 7, "i")
    child = book(preview)["branches"][1]["status"]["Live"]
    assert child["note"]["source"]["point"] == {"branch": 1, "turn": 2}
    assert child["state"] == broken
    accepted(preview, 8, "v")
    accepted(preview, 9, "m")
    child = book(preview)["branches"][1]["status"]["Live"]
    assert child["state"]["supply"]["tick"] == 5 and child["state"]["broken"]
    assert child["state"]["coins"] == 1
    assert book(preview)["branches"][0] == stored["branches"][0]
    command("stop-project")
    until(lambda: not window(), "Stop")
    print("Created Supply via shell. Play accepted script and blocks, isolated archive and imported evidence.")

    revision = 9
    for _ in range(2):
        command("run-project")
        focus()
        for selected in [1, 2]:
            revision += 1
            accepted(preview, revision, "Tab")
            assert book(preview)["selected"] == selected
        command("stop-project")
        until(lambda: not window(), "Stop after reopen")
        assert book(preview)["branches"][1]["status"]["Live"] == child
    assert book(preview)["ticket"]["revision"] == 13
    print("Two native Play reopens kept both heads and the note.")

    command("run-project")
    focus()
    press("i")
    index = folder / "project.blockloom"
    source = index.read_bytes()
    current = json.loads(source)
    current["systems"]["checkpoint"] = {**policy, "archive":False, "import":False}
    before = preview.read_bytes()
    replacement = folder / "changed"
    replacement.write_text(json.dumps(current))
    replacement.replace(index)
    until(lambda: not window(), "permission revocation during playback")
    until(lambda: not command("state")["state"]["running"], "editor sees player exit")
    assert preview.read_bytes() == before
    index.write_bytes(source)
    print("Revocation during archive viewing ended Play without touching a head.")

    command("set-checkpoint-room", path=str(folder), expected=policy,
            spec=dict(policy, export_archive=True))
    before = preview.read_bytes()
    built = command("build-game", path=str(root / "builds"))["result"]
    binary = Path(built["binary"])
    assert binary.is_relative_to(root / "builds")
    with zipfile.ZipFile(built["archive"]) as package:
        names = package.namelist()
        assert any(n.endswith("/game/game.pack") for n in names)
        assert not any("/checkpoints/" in n or "/saves/" in n or n.endswith(".rs") for n in names)
        assert package.testzip() is None
        outer = root / "unzipped"
        for info in package.infolist():
            assert (outer / info.filename).resolve().is_relative_to(outer)
            output = Path(package.extract(info, outer))
            if info.external_attr >> 16 & 0o111:
                output.chmod(0o755)
        unzipped = outer / binary.relative_to(Path(built["dir"]).parent)
        assert os.access(unzipped, os.X_OK)
        assert os.access(unzipped.with_name(".blockloom-player"), os.X_OK)

    def batch(*args, program=binary):
        result = subprocess.run([program, "--batch", *args], text=True, capture_output=True,
                                timeout=30, check=True)
        rows = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
        assert len(rows) == 1 + len(args)
        return rows

    rows = batch("key=j", "key=w", "key=k", "key=b", "cut", "archive", "import")
    assert rows[0]["turn"] == 0 and rows[0]["observation"] is None
    assert rows[-1]["room"]["broken"] and not rows[-2]["display"]["broken"]
    assert rows[-1]["observation"]["source"] == rows[-2]["archive"]
    assert rows[-1]["room"]["supply"]["tick"] == 2
    used = batch("key=v", "key=m")[-1]
    assert used["room"]["supply"]["tick"] == 4 and used["room"]["broken"]
    assert used["observation"] == rows[-1]["observation"]
    player = family / "player/heads"
    assert book(player)["ticket"]["family"] != book(preview)["ticket"]["family"]
    assert preview.read_bytes() == before
    print("Built a fresh local generation. ZIP, granted export, Rust binding and separate player family passed.")

    snapshot = player.read_bytes()
    assert batch(program=unzipped)[0]["observation"] == used["observation"]
    command("set-checkpoint-room", path=str(folder), expected=dict(policy, export_archive=True),
            spec=policy)
    restricted = Path(command("build-game", path=str(root / "builds"))["result"]["binary"])
    assert restricted != binary and restricted.is_relative_to(root / "builds")
    locked, = batch(program=restricted)
    assert locked["observation"] is None and locked["room"] == used["room"]
    for action in ["archive", "evidence", "key=v", "key=m"]:
        result = subprocess.run([restricted, "--batch", action], capture_output=True,
                                text=True, timeout=30)
        assert result.returncode != 0 and "panicked" not in result.stderr, result
        assert player.read_bytes() == snapshot
    child = subprocess.Popen([unzipped])
    try:
        focus()
        press("i")
        received = unzipped.parent / "game/game.pack"
        next_pack = received.with_suffix(".next")
        next_pack.write_bytes((restricted.parent / "game/game.pack").read_bytes())
        next_pack.replace(received)
        assert child.wait(timeout=20) == 0
    finally:
        if child.poll() is None:
            child.kill()
            child.wait(timeout=10)
    assert player.read_bytes() == snapshot
    assert batch()[0]["observation"] == used["observation"]
    print("Revoked archive and decisions in the new build. Replacing the extracted pack stopped the open archive.")

    child = subprocess.Popen([binary])
    try:
        focus()
        revision = book(player)["ticket"]["revision"]
        press("t")
        accepted(player, revision + 1, "Return")
        press("t")
        accepted(player, revision + 2, "Return")
        assert book(player)["custody"]["trips"]
        child.kill()
        child.wait(timeout=10)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait(timeout=10)
    for _ in range(2):
        transit, = batch()
        assert transit["phase"] == "Transit" and transit["holder"] is None
        assert transit["controls"] == 0 and not transit["spendable"]
    rows = batch("ready", "activate", "acknowledge", "spend", "advance")
    assert [r["controls"] for r in rows] == [0, 0, 0, 1, 1, 1]
    assert rows[-1]["branch"] == 1 and not rows[-1]["room"]["broken"]
    assert rows[-1]["room"]["supply"]["stock"] == 2 and rows[-1]["spent"]
    assert preview.read_bytes() == before
    print("Killed the windowed export during transit. Two cold opens, one activation, one spend passed.")

    spent = player.read_bytes()
    archive = root / "source.zip"
    command("export-project", path=str(archive))
    with zipfile.ZipFile(archive) as source:
        assert source.read("assets/scripts/controls.rs") == script.read_bytes()
        assert not any(n.startswith((".blockloom/", "checkpoints/", "saves/"))
                       for n in source.namelist())
    command("close-project")
    imported = command("import-project", path=str(archive))["state"]["project"]
    assert imported["id"] != state["project"]["id"]
    assert imported["systems"]["checkpoint"] == policy
    new_family = family.parent / imported["id"]
    assert not new_family.exists()
    command("run-project")
    focus()
    fresh = new_family / "preview/heads"
    accepted(fresh, 1, "w")
    accepted(fresh, 2, "q")
    copy = book(fresh)
    branch, = copy["branches"]
    assert branch["status"]["Live"]["state"]["supply"]["tick"] == 1
    assert branch["status"]["Live"]["state"]["coins"] == 0
    assert branch["checkpoints"] and not copy["custody"]["trips"]
    assert copy["ticket"]["family"] not in (book(player)["ticket"]["family"],
                                             book(preview)["ticket"]["family"])
    command("stop-project")
    until(lambda: not window(), "Stop after import")
    assert preview.read_bytes() == before and player.read_bytes() == spent
    print("Source ZIP import kept the edited script and blocks. Play started a separate empty family.")


def run(shell):
    with tempfile.TemporaryDirectory(prefix="loom-play-") as tmp:
        root = Path(tmp).resolve()
        env = dict(os.environ, HOME=tmp, BLOCKLOOM_DATA_DIR=tmp, BLOCKLOOM_HUB_DIR=tmp + "/hub",
                   XDG_RUNTIME_DIR=tmp, XDG_SESSION_TYPE="x11", XDG_CONFIG_HOME=tmp + "/config",
                   XDG_DATA_HOME=tmp + "/data", XDG_CACHE_HOME=tmp + "/cache",
                   XDG_STATE_HOME=tmp + "/state")
        for key in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS",
                    "BLOCKLOOM_STAGED_SHELL_SOURCE", "BLOCKLOOM_PLAYERS", "BLOCKLOOM_RUNTIME"]:
            env.pop(key, None)
        subprocess.run(["xvfb-run", "-a", "--server-args=-screen 0 1280x800x24",
                        sys.executable, str(Path(__file__).resolve()), "--private", str(shell), str(root)],
                       check=True, timeout=600, env=env)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--private":
        profile = Path(sys.argv[3])
        if ("xvfb-run." not in os.environ.get("XAUTHORITY", "")
                or not profile.is_absolute() or not profile.name.startswith("loom-play-")
                or os.environ.get("HOME") != str(profile)
                or os.environ.get("BLOCKLOOM_DATA_DIR") != str(profile)
                or os.environ.get("BLOCKLOOM_HUB_DIR") != str(profile / "hub")
                or (profile / "blockloom").exists()):
            raise SystemExit("This check needs a private display and profile. Run without --private.")
        bridge_window(Path(sys.argv[2]).with_name("blockloom-runtime"), profile)
        with subprocess.Popen([sys.argv[2]], text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, bufsize=1) as proc:
            try:
                drive(proc, profile)
            finally:
                proc.stdin.close()
                proc.wait(timeout=20)
    else:
        if "--verify-hud" in sys.argv:
            sys.argv.remove("--verify-hud")
            os.environ["LOOM_HUD_EVIDENCE"] = tempfile.mkdtemp(prefix="loom-hud-")
            print("Courier prompt evidence in", os.environ["LOOM_HUD_EVIDENCE"], flush=True)
        else:
            os.environ.pop("LOOM_HUD_EVIDENCE", None)
        run(Path(sys.argv[1] if len(sys.argv) > 1 else "target/debug/blockloom-shell").resolve())

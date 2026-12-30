"""Private Xwayland seat for the native player and valve input measurements."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

CASES = ("yard", "sparse", "sparse_control", "dense", "dense_control", "stress", "control")


def trials(path, resume, count, settings, player, packs, tools=()):
    """Resume only identical artifacts and a complete prefix of the rotating order."""
    config = path.with_suffix(".config.json")
    digests = {}
    for source in [player, *tools, *(packs / f"{name}.pack" for name in CASES)]:
        with source.open("rb") as stream:
            digests[source.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    session = dict(settings=settings, sha256=digests)
    if resume:
        if json.loads(config.read_text()) != session:
            raise RuntimeError("Changed measurement inputs: use a new output directory")
    else:
        config.write_text(json.dumps(session, indent=2) + "\n")
    done = [json.loads(s) for s in path.read_text().splitlines()] if path.exists() else []
    order = [(i, CASES[(i + n) % len(CASES)]) for i in range(count)
             for n in range(len(CASES))]
    if [(row["trial"], row["label"]) for row in done] != order[:len(done)]:
        raise RuntimeError("Incomplete measurement log: inspect the last record before resuming")
    return done, order[len(done):]


@contextmanager
def private_display(out):
    with tempfile.TemporaryDirectory(prefix="loom-material-") as tmp:
        root = Path(tmp)
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY",
                     "DBUS_SESSION_BUS_ADDRESS", "SESSION_MANAGER", "SWAYSOCK", "I3SOCK"):
            env.pop(name, None)
        for directory in ("config", "cache", "data"):
            (root / directory).mkdir()
        audio = root / "asound.conf"
        audio.write_text("pcm.!default { type null }\n")
        env.update(XDG_RUNTIME_DIR=tmp, XDG_CONFIG_HOME=str(root / "config"),
                   XDG_CACHE_HOME=str(root / "cache"), XDG_DATA_HOME=str(root / "data"),
                   XDG_SESSION_TYPE="wayland", ALSA_CONFIG_PATH=str(audio))
        launch = root / "ready"
        launch.write_text('#!/bin/sh\ncd "$XDG_RUNTIME_DIR" || exit 1\n'
                          'exec Xwayland -geometry 1600x1000 -displayfd 1 '
                          '-noreset -nolisten tcp > seat\n')
        launch.chmod(0o700)
        log = out / "compositor.log"
        command = ["dbus-run-session", "--", "kwin_wayland", "--virtual", "--width", "1600",
                   "--height", "1000", "--socket", "wayland-material",
                   "--no-lockscreen", "--no-global-shortcuts", "--no-kactivities",
                   "--exit-with-session", launch]
        with log.open("w") as stream:
            server = subprocess.Popen(command, stdout=stream, stderr=subprocess.STDOUT,
                                      env=env, start_new_session=True)
        try:
            limit = time.monotonic() + 30
            seat = root / "seat"
            while not seat.exists() or not seat.read_text().strip().isdigit():
                if server.poll() is not None or time.monotonic() > limit:
                    raise RuntimeError(f"Private display unavailable: inspect {log}")
                time.sleep(.1)
            x = f":{int(seat.read_text())}"
            if not (root / "wayland-material").is_socket() or x == os.environ.get("DISPLAY"):
                raise RuntimeError("Unexpected seat: check the private compositor")
            env.update(DISPLAY=x, XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11")
            yield env
        finally:
            if server.poll() is None:
                os.killpg(server.pid, signal.SIGTERM)
                server.wait(timeout=10)


def window(x, player):
    from Xlib import X, Xatom, error

    start = time.monotonic()
    pid = x.intern_atom("_NET_WM_PID")
    while player.poll() is None and time.monotonic() - start < 60:
        for w in x.screen().root.query_tree().children:
            try:
                owner = w.get_full_property(pid, Xatom.CARDINAL)
                if not owner or owner.value[0] != player.pid:
                    continue
                g = w.get_geometry()
                if w.get_attributes().map_state == X.IsViewable and g.width >= 640 and g.height >= 360:
                    w.set_input_focus(X.RevertToParent, X.CurrentTime)
                    x.sync()
                    return w
            except error.BadWindow:
                continue
        time.sleep(.1)
    raise RuntimeError("The player did not open its window")

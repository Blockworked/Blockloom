"""Held-out keyboard and AT-SPI tape for the Linux export from scripts/layout-smoke.py."""
import hashlib
import json
import os
import re
import time

import numpy as np
from PIL import ImageGrab


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def inventory(launcher, path):
    root = launcher.parent
    assert (root / "game/game.pack").is_file()
    assert (root / ".blockloom-player").is_file()
    files = {}
    for file in sorted(root.rglob("*")):
        if file.is_file():
            with file.open("rb") as stream:
                files[file.relative_to(root).as_posix()] = hashlib.file_digest(stream, "sha256").hexdigest()
    receipt = root.parent.parent / "receipt.json"
    if receipt.exists():
        assert json.loads(receipt.read_text())["shipped"] == files, "Export differs from build receipt"
    write(path, files)
    return files


def positions(image):
    """Find connected game landmarks by color in the software Vulkan frame."""
    w, h = image.size
    pixels = np.asarray(image, dtype=np.int16)

    def center(color, minimum, box, bounds=False):
        x0, y0, x1, y1 = box
        delta = pixels[y0:y1, x0:x1] - np.array(color, dtype=np.int16)
        y, x = np.where(np.max(np.abs(delta), axis=2) <= 12)
        if len(x) < minimum:
            return None
        if bounds:
            # The bell clapper can match the copper gate. Keep the 112 px doorway.
            mask = (np.abs(x - np.median(x)) < 66) & (np.abs(y - np.median(y)) < 66)
            x, y = x[mask], y[mask]
            if len(x) < minimum:
                return None
            return [float(x.min()+x.max()+1)/2+x0, float(y.min()+y.max()+1)/2+y0]
        return [round(float(np.median(x)) + x0, 2), round(float(np.median(y)) + y0, 2)]

    return dict(
        player=center((197, 192, 174), 100, (w//2 - 130, h//2 - 130, w//2 + 130, h//2 + 130)),
        gate=center((198, 145, 91), 150, (0, 0, w, h), True)
             or center((201, 110, 84), 150, (0, h//2 - 85, w, h//2 + 85), True),
        south_gate=center((201, 110, 84), 150, (0, h//2 + 100, w, h), True),
        bell=center((203, 168, 90), 100, (w//2 + 85, 0, w, h)),
        flower=center((204, 135, 151), 70, (0, 0, w, h//2 + 40)),
    )


def check_lock(image, gate):
    """Look for the shackle and keyhole in grayscale, including on horizontal doors."""
    luma = image.convert("L")
    x, y = map(round, gate)
    dark = [(0,-14), (-8,-6), (8,-6), (0,-2), (-7,4), (7,4)]
    light = [(0,-8), (0,3), (0,8)]
    assert max(luma.getpixel((x+i, y+j)) for i,j in dark) < 80, gate
    assert min(luma.getpixel((x+i, y+j)) for i,j in light) > 150, gate


def check_text(image, scale, directions=False):
    """Check the visible text bounds independently of the accessible names."""
    pixels = np.asarray(image)
    panels = np.all(pixels == (20, 36, 57), axis=2)
    height = image.height
    sizes = []
    for top, bottom in ((0, height // 2), (height // 2, height)):
        y, x = np.where(panels[top:bottom])
        assert len(x), "Missing objective or control panel"
        x0, x1 = int(x.min()), int(x.max()) + 1
        y0, y1 = top + int(y.min()), top + int(y.max()) + 1
        ink = pixels[y0:y1, x0:x1]
        # White text and gold progress text both have bright red and green.
        rows, columns = np.where((ink[:, :, 0] > 210) & (ink[:, :, 1] > 195))
        assert len(rows) > 200
        assert min(rows) > 2 and max(rows) < y1 - y0 - 3, "Clipped text vertically"
        assert min(columns) > 2 and max(columns) < x1 - x0 - 3, "Clipped text horizontally"
        sizes.append(y1 - y0)
    if directions:
        assert sizes[1] > (168 if scale == 2 else 74), sizes
    elif scale == 2:
        assert sizes[0] > 105 and sizes[1] > 75, sizes
    else:
        assert 50 < sizes[0] < 100 and 48 < sizes[1] < 85, sizes
    return sizes


def walk(app, window, accessible, xdo, out, scale):
    start = time.monotonic()
    tape = []

    def elapsed():
        return round(time.monotonic() - start, 3)

    def frame():
        if app.poll() is not None or xdo("getwindowfocus") != window:
            raise RuntimeError("Player lost focus on the private display")
        return ImageGrab.grab(xdisplay=os.environ["DISPLAY"], bbox=rect).convert("RGB")

    def save(name):
        image = frame()
        image.save(out / f"{name}.png")
        points = positions(image)
        if name in ("01-entry", "02-closed", "03-still-closed"):
            check_lock(image, points["gate"])
            if points["south_gate"]:
                check_lock(image, points["south_gate"])
        tree = accessible()
        write(out / f"{name}.atspi.json", tree)
        labels = [node["name"] for node in tree if node.get("name")]
        heights = check_text(image, scale, any(s.startswith("Room ") for s in labels))
        tape.append(dict(frame=name, elapsed=elapsed(), points=points, labels=labels, panel_heights=heights))
        print(name, points, labels, flush=True)
        return points

    def hold(key, seconds):
        assert app.poll() is None and xdo("getwindowfocus") == window
        down_at = elapsed()
        xdo("keydown", "--delay", 0, key)
        try:
            time.sleep(seconds)
        finally:
            xdo("keyup", "--delay", 0, key)
        tape.append(dict(key=key, down=down_at, up=elapsed()))
        time.sleep(.65)

    left, right, up, down = ("a", "d", "w", "s") if scale == 1 else ("Left", "Right", "Up", "Down")

    def center_by_text(room):
        # Use the AT-SPI tree alone to read the turn and correct both axes.
        keys = {"left": left, "right": right, "up": up, "down": down}
        for _ in range(8):
            hold("h", .18)
            labels = [n["name"] for n in accessible() if n["role"] == "54"]
            hint = next((s for s in labels if s.startswith(f"Room {room}.")), None)
            assert hint, (room, labels)
            tape.append(dict(read=hint, elapsed=elapsed()))
            if "Near the center." in hint:
                return
            match = re.search(r"To center go (\d+) px (left|right|up|down)\.", hint)
            assert match, hint
            hold(keys[match[2]], int(match[1])/240.)
        raise AssertionError(f"Could not reach the center of room {room} from directions")

    def align(item, axis, room):
        if scale == 2:
            center_by_text(room)
            return
        for _ in range(6):
            points = positions(frame())
            player, target = points["player"], points[item]
            if not player or not target:
                return
            error = target[axis] - player[axis]
            if abs(error) < 15:
                return
            hold((left, right, up, down)[2 * axis + int(error > 0)], min(1.65, abs(error) / 240))

    xdo("mousemove", "--window", window, 2, 2)
    geom = dict(line.split("=", 1) for line in xdo("getwindowgeometry", "--shell", window).splitlines())
    x, y, w, h = [int(geom[k]) for k in ("X", "Y", "WIDTH", "HEIGHT")]
    rect = (x, y, x + w, y + h)
    print("Player", app.pid, "size", w, h, "scale", scale, flush=True)
    try:
        while elapsed() < 100:
            if any(node.get("name") == "Press H for exits" for node in accessible()):
                break
            time.sleep(.35)
        else:
            raise TimeoutError("Missing accessible hint on startup")
        time.sleep(1.)
        initial = save("01-entry")
        hold(right, 1.7)
        closed = save("02-closed")

        def gap(points):
            return points["gate"][0] - points["player"][0]

        assert 140 < gap(initial) < 182 and 15 < gap(closed) < 44

        def evidence(name, *words):
            tree = json.loads((out / f"{name}.atspi.json").read_text())
            statuses = [node["name"] for node in tree if node["role"] == "54"]
            controls = [node["name"] for node in tree if node["role"] == "29"]
            assert len(statuses) == 3 and len(controls) == 1, (name, tree)
            assert "WASD" in controls[0] and "arrow" in controls[0]
            assert all(any(w in s for s in statuses) for w in words), (name, words, statuses)
            if scale == 2 and name in ("03-return", "04-orchard", "07-mint"):
                assert any("Near the center." in s for s in statuses), (name, statuses)
            elif name != "02-directions" and not (not district and name == "05-open" and scale == 2):
                assert "Press H for exits" in statuses, (name, statuses)

        district = os.path.basename(app.args[0]) == "Bell district"
        hold("h", .18)
        directions = save("02-directions")
        sign = "Room 4. Exits up, down, left." if district else "Room 2. Exits up, left."
        evidence("02-directions", sign, "Gate right.", "To center go 130 px left.")
        assert abs(gap(directions) - gap(closed)) < 2, "Asking for exits moved the player"
        if district:
            assert initial["south_gate"] and closed["south_gate"]
            evidence("01-entry", "Pick 2 flowers", "0 of 3")
            evidence("02-closed", "Pick 2 flowers", "0 of 3")
            hold(left, 2.)
            save("03-rose")
            evidence("03-rose", "Pick 2 flowers", "1 of 3")
            hold(right, 2.6)
            half = save("03-still-closed")
            assert half["south_gate"] and 15 < gap(half) < 44
            evidence("03-still-closed", "Pick 2 flowers", "1 of 3")
            hold(left, 3.75)
            save("04-lime")
            evidence("04-lime", "Gates open", "2 of 3")
            hold(right, 3.)
            opened = save("05-open")
            assert not opened["gate"] and not opened["south_gate"]
            evidence("05-open", "Gates open", "2 of 3")
            hold(right, 4.)
            save("06-bell")
            evidence("06-bell", "rang the bell", "2 of 3")
            # Return from the outer wall to the vertical passage and go north.
            hold(left, .54)
            align("flower", 0, 1)
            hold(up, 1.45)
            align("flower", 1, 8)
            save("07-mint")
            evidence("07-mint", "rang the bell", "3 of 3")
            return

        hold(left, .54)
        align("flower", 0, 2)
        save("03-return")
        hold(up, 1.46)
        align("flower", 1, 4)
        orchard = save("04-orchard")
        hold(down, 1.46)
        align("bell", 1, 2)
        opened = save("05-open")
        hold(right, 1.55)
        won = save("06-bell")
        time.sleep(1.2)
        save("07-late")

        assert not opened["gate"] and not won["gate"]
        assert initial["flower"] and not orchard["flower"]
        evidence("01-entry", "Pick 1 flower", "0 of 1")
        evidence("02-closed", "Pick 1 flower", "0 of 1")
        evidence("04-orchard", "Gate open", "1 of 1")
        evidence("05-open", "Gate open", "1 of 1")
        for name in ("06-bell", "07-late"):
            evidence(name, "rang the bell", "1 of 1")
    finally:
        write(out / "tape.json", tape)


def walk_editor(app, window, xdo, out, orchard):
    """Observe the embedded view, whose game HUD is drawn inside the editor texture."""
    import io
    import subprocess as sp

    def frame():
        if app.poll() is not None or xdo("getwindowfocus") != window:
            raise RuntimeError("Game view lost focus")
        return ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).convert("RGB")

    def hold(key, seconds):
        assert xdo("getwindowfocus") == window
        xdo("keydown", "--delay", 0, key)
        try:
            time.sleep(seconds)
        finally:
            xdo("keyup", "--delay", 0, key)
        time.sleep(.55)

    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        image = frame()
        panel = np.all(np.asarray(image) == [20, 36, 57], axis=2)
        rows = np.where(panel.sum(axis=1) > 220)[0]
        if len(rows) > 70 and rows[-1] - rows[0] > 350:
            break
        time.sleep(.35)
    else:
        raise TimeoutError("The game objective and keyboard hint did not appear")
    top = int(rows.min())
    left = int(np.where(panel[top:top+68].sum(axis=0) > 25)[0].min())
    box = (left - 12, top - 12, left + 576, int(rows.max()) + 13)

    def goal(view):
        # The desktop exposes the Game view as a single surface. Read the painted text.
        crop = view.crop((12, 12, 387, 80)).convert("L")
        binary = crop.point(lambda p: 255 if p < 150 else 0).resize((1125, 204))
        buffer = io.BytesIO()
        binary.save(buffer, format="PNG")
        text = sp.run(["tesseract", "stdin", "stdout", "--psm", "6"], input=buffer.getvalue(),
                      check=True, stdout=sp.PIPE, timeout=10).stdout.decode().strip()
        print(text.replace("\n", " / "), flush=True)
        return text

    def approach(name, color, label):
        for _ in range(12):
            image = frame()
            view = image.crop(box)
            text = goal(view)
            if label in text and "1 of 1" in text:
                image.save(out / f"{name}.png")
                (out / f"{name}.txt").write_text(text + "\n")
                return
            player = positions(view)["player"]
            y, x = np.where(np.max(np.abs(np.asarray(view, dtype=np.int16) - np.array(color)), axis=2) < 12)
            if not player or len(x) < 60:
                raise AssertionError(f"Missing landmark for {name}")
            dx = np.median(x) - player[0]
            dy = np.median(y) - player[1]
            if abs(dy) > 13:
                hold("s" if dy > 0 else "w", min(1.2, abs(dy) / 260))
            else:
                hold("d" if dx > 0 else "a", min(1.2, max(.08, abs(dx) / 260)))
        raise AssertionError(f"Game view did not show {label}")

    image.save(out / "08-play.png")
    check_lock(image.crop(box), positions(image.crop(box))["gate"])
    assert "Pick 1 flower" in goal(image.crop(box))
    toward, back = {(0, 1): ("w", "s"), (0, -1): ("s", "w"), (-1, 0): ("a", "d")}[tuple(orchard)]
    hold(toward, 1.35)
    approach("09-flower", (204, 135, 151), "Gate open")
    hold(back, 1.33)
    hold("d", .48)
    approach("10-bell", (203, 168, 90), "rang the bell")

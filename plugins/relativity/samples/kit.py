"""What both clock galleries share: the shell, block values, the hall and the
screen. The galleries differ only in where their facts come from."""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
PLUGIN = "com.blockworked.relativity"


class Shell:
    def __init__(self, data):
        exe = os.environ.get("BLOCKLOOM_SHELL")
        if not exe:
            builds = [ROOT / "target" / kind / "blockloom-shell" for kind in ("release", "debug")]
            exe = next((str(b) for b in builds if b.exists()), None)
        if not exe:
            sys.exit("build the shell first: cargo build -p blockloom-app --bin blockloom-shell")
        self.p = subprocess.Popen(
            [exe, "--no-state"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            env=dict(os.environ, BLOCKLOOM_DATA_DIR=str(data)),
        )

    def __call__(self, command, /, **args):
        line = command + "".join(f" {k}={json.dumps(v)}" for k, v in args.items())
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()
        answer = json.loads(self.p.stdout.readline())
        if not answer["ok"]:
            sys.exit(f"{command}: {answer['error']}")
        return answer["result"]


def slot(value):
    if isinstance(value, dict):
        return value
    if isinstance(value, bool):
        return op("True" if value else "False")
    return {"kind": "Text" if isinstance(value, str) else "Number", "value": value}


def var(name):
    return {"kind": "Var", "name": name}


def op(name, *args):
    return {"kind": "Op", "op": name, "args": [slot(a) for a in args]}


def join(*parts):
    parts = [slot(p) for p in parts]
    whole = parts[0]
    for part in parts[1:]:
        whole = op("Join", whole, part)
    return whole


def read(block, *args):
    return op("PluginRead", PLUGIN, block, *args)


def do(block, *args):
    return {"type": "PluginBlock", "plugin": PLUGIN, "block": block, "args": [slot(a) for a in args]}


def when(block, event, *args):
    return {"type": "WhenPlugin", "plugin": PLUGIN, "block": block, "event": event, "args": list(args)}


def put(name, value):
    return {"type": "SetVariable", "name": name, "value": slot(value)}


def add(name, value):
    return {"type": "ChangeVariable", "name": name, "value": slot(value)}


def check(condition, *then, other=None):
    if other is None:
        return {"type": "If", "condition": condition, "body": list(then)}
    return {"type": "IfElse", "condition": condition, "then_body": list(then), "else_body": list(other)}


def forever(*body):
    return {"type": "Forever", "body": list(body)}


def wait(seconds):
    return {"type": "Wait", "duration": slot(seconds)}


def say(message):
    return {"type": "Broadcast", "name": message}


def verb(name, *args):
    return {"type": "Verb", "verb": name, "args": [slot(a) for a in args]}


def expect(condition, message):
    return verb("expect", condition, message)


def made_id(result):
    return result["id"] if isinstance(result, dict) else result


class Game:
    """A new project with an empty hall in it."""

    def __init__(self, name, argv):
        flat = [a for a in argv if not a.startswith("--")]
        self.place = Path(flat[0] if flat else Path.home() / "Blockloom/projects").resolve()
        self.folder = self.place / name
        if self.folder.exists():
            sys.exit(f"{self.folder} is already there: move it, or give another folder")
        self.place.mkdir(parents=True, exist_ok=True)
        data = os.environ.get("BLOCKLOOM_DATA_DIR", self.place / ".blockloom-data")
        self.sh = Shell(data)
        self.sh("create-project", name=name, location=str(self.place), mode="ThreeD")
        self.names = {}
        self.sh("save-project")
        for scene in (self.folder / "assets/scenes").glob("*.blockscene"):
            self.starters = [actor["id"] for actor in json.loads(scene.read_text())["actors"]]

    def install(self):
        package = ROOT / "target/plugins" / PLUGIN
        if not (package / "plugin.json").exists():
            sys.exit(f"seal the plugin into {package} first (just relativity-plugin)")
        # Inside the project, so it opens on a computer without this repository.
        shutil.copytree(package, self.folder / "plugins" / PLUGIN)
        self.sh("plugin-install", id=PLUGIN, source=f"path:plugins/{PLUGIN}", offline=True)

    def actor(self, name, visual, position, visible=True, solid=False, rotation=(0, 0, 0)):
        shape = visual["shape"]
        actor = made_id(self.sh("add-actor", shape=shape, name=name))
        self.sh("rename-actor", actorId=actor, name=name)
        self.sh("set-actor-visual", actorId=actor, visual=visual)
        self.sh("set-actor-placement", actorId=actor, placement={
            "position": list(position), "rotation": list(rotation), "scale": 1.0})
        if not solid:
            self.sh("remove-actor-component", actorId=actor, name="Body")
        if not visible:
            self.sh("set-actor-visible", actorId=actor, visible=False)
        self.names[name] = actor
        return actor

    def clear_starters(self):
        for actor in self.starters:
            self.sh("remove-actor", actorId=actor)

    def strand(self, actor, *blocks, column=0):
        """A stack of blocks on an actor, laid out so none overlap."""
        self.sh("select-actor", actorId=actor)
        spots = self.__dict__.setdefault("spots", {})
        y = spots.get((actor, column), 0)
        self.sh("paste-instructions", x=column * 620, y=y, instructions=list(blocks))
        spots[(actor, column)] = y + 110 + 46 * sum(size(b) for b in blocks)

    def variables(self, *names):
        for name in names:
            self.sh("create-variable", name=name, scope="global")

    def look(self, camera, target):
        self.sh("set-camera", camera={"position": list(camera), "look_at": list(target), "zoom": 1.0})

    def done(self):
        self.sh("save-project")
        out = Path(next((a[6:] for a in sys.argv if a.startswith("--out=")), self.place))
        if "--export" in sys.argv:
            self.sh("export-project", path=str(out / f"{self.folder.name}.blockloom"))
        print(f"made {self.folder}")


def size(block):
    inside = [b for key in ("body", "then_body", "else_body") for b in block.get(key, [])]
    return 1 + sum(size(b) for b in inside) + (1 if inside else 0)


# The screen ---------------------------------------------------------------

INK = "#E9EAF2"
SOFT = "#9AA3B8"
CARD = "#10141EE6"
KEY = "#252C3D"


# Which variable each part of the screen shows, as `feed` writes them.
FED = []


def feed():
    """Blocks that put every variable on the screen."""
    return [{"type": "SetUiProp", "prop": prop, "element": slot(name), "value": var(source)}
            for name, prop, source in FED]


def widget(name, kind, text="", parent="", at=("TopLeft", 0, 0), size=(0, 0), layout=None,
           bind=None, shown=None, paint=None, label="", tip=""):
    if bind:
        FED.append((name, "Text", bind))
    if shown:
        FED.append((name, "Visible", shown))
    out = {
        "element": {
            "id": name, "kind": kind, "content": text, "anchor": at[0], "offset": [at[1], at[2]],
            "size": list(size), "parent": parent, "modal": False, "range": [0, 100],
            "value": {"kind": "Text", "value": ""},
        },
        "style": {"normal": paint or {}},
    }
    if layout:
        out["layout"] = layout
    if kind == "Button":
        normal = {"background": KEY, "text_color": INK, "text_size": 15, "radius": 6}
        out["style"] = {
            "normal": {**normal, **(paint or {})},
            "hover": {"background": "#35405A"},
            "pressed": {"background": "#465576"},
            "focused": {"border_color": "#F2C14E", "border_width": 2},
        }
    if label:
        out["access"] = {"label": label}
    if tip:
        out["tooltip"] = tip
    return out


def words(name, parent, bind=None, text="", tall=16, color=INK, wide=0, shown=None):
    layout = {"width": {"Px": wide}, "height": "Auto"} if wide else None
    return widget(name, "Label", text, parent, bind=bind, shown=shown, layout=layout,
                  paint={"text_color": color, "text_size": tall})


def key(name, text, parent, wide, bind=None, shown=None, label="", tip=""):
    return widget(name, "Button", text, parent, size=(wide, 0), bind=bind, shown=shown,
                  label=label, tip=tip,
                  layout={"width": {"Px": wide} if wide else "Auto", "height": "Auto", "padding": [11, 8, 11, 8]})


def row(name, parent, shown=None):
    return widget(name, "HorizontalBox", "", parent, shown=shown,
                  layout={"width": "Auto", "height": "Auto", "gap": 6})


def card(name, at, wide):
    return widget(name, "VerticalBox", "", at=at, size=(wide, 0),
                  layout={"width": {"Px": wide}, "height": "Auto", "padding": [14, 12, 14, 12], "gap": 8},
                  paint={"background": CARD, "radius": 10})


ANSWERS = 5
# Variables the screen shows. Whoever fills them decides what it knows.
SHOWN = ["status", "run label", "question place", "question words", "question state", "said", "record",
         "replaying", "asking elsewhere", "go label"] + [
    f"{what} {i}" for i in range(1, ANSWERS + 1) for what in ("answer", "has answer")]


def screen(observers):
    """Who to look from, the beat's controls and the question card."""
    w = [card("view card", ("TopLeft", 16, 16), 330)]
    w += [words("view title", "view card", bind="status", tall=18, wide=300)]
    w += [row("observers", "view card")]
    for i, name in enumerate(observers, 1):
        w.append(key(f"look {i}", name, "observers", 94, label=f"Look from {name}"))
    w += [
        words("record title", "view card", text="What it knows", tall=13, color=SOFT),
        words("record", "view card", bind="record", tall=14, wide=300),
        card("question card", ("TopRight", -16, 16), 350),
        row("question row", "question card"),
        key("question back", "<", "question row", 40, label="Question before"),
        widget("question place", "Label", "", "question row", bind="question place",
               layout={"width": {"Px": 222}, "height": "Auto"},
               paint={"text_color": SOFT, "text_size": 13}),
        key("question on", ">", "question row", 40, label="Next question"),
        words("question words", "question card", bind="question words", tall=19, wide=320),
        key("go there", "", "question card", 320, bind="go label", shown="asking elsewhere"),
    ]
    for i in range(1, ANSWERS + 1):
        w.append(key(f"answer {i}", "", "question card", 320, bind=f"answer {i}", shown=f"has answer {i}"))
    w += [
        words("question state", "question card", bind="question state", tall=14, color="#F2C14E", wide=320),
        words("said", "question card", bind="said", tall=15, wide=320),
        widget("bar", "HorizontalBox", "", at=("Bottom", 0, -16), size=(0, 0),
               layout={"width": "Auto", "height": "Auto", "gap": 6, "padding": [10, 8, 10, 8]},
               paint={"background": CARD, "radius": 10}),
        key("run", "Run", "bar", 84, bind="run label", tip="P"),
        key("next", "Next arrival", "bar", 0, tip="X"),
        key("bit", "Half a beat", "bar", 0, tip="H"),
        key("replay", "Replay", "bar", 0, tip="R"),
        key("now", "Back to now", "bar", 0, shown="replaying", tip="R"),
        key("again", "Start again", "bar", 0, tip="B"),
        key("save", "Save", "bar", 0, tip="K"),
        key("open", "Open", "bar", 0, tip="L"),
        key("new", "New puzzle", "bar", 0, tip="N"),
    ]
    return {
        "widgets": w, "theme": "Dark", "scale": "ScaleWithSize", "reference_size": [1280, 720],
        "safe_area": [0, 0, 0, 0], "version": 1,
    }


def press(button, *keys):
    """Every hat a control answers to: its button and its keys."""
    return [{"type": "WhenUiClicked", "element": button}] + [
        {"type": "WhenKeyPressed", "key": k} for k in keys]


def hall_room(game, wide=17.0):
    """Floor and light round the exhibit."""
    game.actor("Floor", {"shape": "Plane", "color": "#10131B", "size": [60, 60]}, (0, -0.15, 0), solid=True)
    world = lambda path, value: game.sh("set-property", target="world", path=path, value=value)
    world("background", "#0B0E15")
    world("lighting.illuminance", 1500.0)
    world("lighting.light_color", "#C9D6FF")
    world("lighting.light_direction", [5.0, 14.0, 12.0])
    world("lighting.ambient_brightness", 520.0)
    world("lighting.shadows.distance", 1.0)

#!/usr/bin/env python3
"""Builds the Ember world project from nothing, with the editor's own commands.

    python3 scripts/ember_world.py --out ~/Blockloom/projects

A volcanic world turns over two towns. A winding fissure opens on it, lights
the one and then the other, and cools by a curve drawn by hand. A small moon
that blocks carry round comes between it and the first town. Every line here is
a command of `blockloom-shell`, which does what the Glows panel, the inspector
and the canvas do: there is no Rust in it and no sample behind it.
"""
import argparse
import json
import math
import os
from pathlib import Path

import smoke

WORLD, MOONLET = "Ember", "Shade"
ASHFORD, CINDER = "Ashford", "Cinder Bay"
ORBIT = "Orbit camera"
CENTER, RADIUS, TURN = (0.0, 260.0, -800.0), 110.0, 120.0
# The second town is as far off, this much farther round.
ROUND = math.radians(115)
BAY = (CENTER[0] + 800 * math.sin(ROUND), 0.0, CENTER[2] + 800 * math.cos(ROUND))


class Maker:
    def __init__(self, shell):
        self.shell = shell
        self.ids = {}
        self.made = 0

    def run(self, command, **args):
        # One JSON object, as the shell takes its arguments too.
        return self.shell.run(f"{command} {json.dumps(args)}")["result"]

    def actor(self, name, visual, at, turn=(0, 0, 0), solid=False, rough=1.0, **material):
        actor = self.run("add-actor", shape=visual["shape"], name=name)
        self.ids[name] = actor
        self.run("set-actor-visual", actorId=actor, visual=visual)
        self.run("set-actor-placement", actorId=actor, placement={"position": at, "rotation": turn, "scale": 1.0})
        if visual["shape"] != "Sphere" or material:
            surface = {"component": "Material", "material": {"roughness": rough, **material}}
            self.run("add-actor-component", actorId=actor, component=surface)
        if solid:
            self.run("add-collider", actorId=actor, collider={"geometry": {"kind": "FromLook"}})
        return actor

    def box(self, name, color, at, size, **more):
        return self.actor(name, {"shape": "Cuboid", "color": color, "size": size}, at, solid=True, **more)

    def hide(self, actor):
        self.run("set-actor-visible", actorId=actor, visible=False)

    def strand(self, actor, *blocks):
        """A hat and what hangs under it, as dragging them out would leave it."""
        self.run("select-actor", actorId=actor)
        x, y = self.made % 6 * 420, self.made // 6 * 700
        self.made += 1
        strand = self.run("add-strand", x=x, y=y, instruction=self.named(blocks[0]))
        for index, block in enumerate(blocks[1:], 1):
            self.run("add-instruction", strandId=strand, path=[{"index": index}], instruction=self.named(block))

    def named(self, block):
        """Every block has an id of its own, the ones inside another too."""
        self.made_blocks = getattr(self, "made_blocks", 0) + 1
        out = {"id": f"ember{self.made_blocks}"}
        for key, value in block.items():
            inside = key.endswith("body") and isinstance(value, list)
            out[key] = [self.named(b) for b in value] if inside else value
        return out


def num(value):
    return {"kind": "Number", "value": float(value)}


def text(value):
    return {"kind": "Text", "value": value}


def op(name, *args):
    return {"kind": "Op", "op": name, "args": list(args)}


def ask(verb, *args):
    return op("Verb", text(verb), *args)


def verb(name, *args):
    return {"type": "Verb", "verb": name, "args": list(args)}


def label(name, anchor, x, width, height):
    yield {
        "type": "ShowLabel", "element": text(name), "text": text(""), "anchor": anchor,
        "x": num(x), "y": num(16), "width": num(width), "height": num(height), "parent": text(""),
    }
    yield {"type": "SetUiProp", "prop": "Background", "element": text(name), "value": text("#101725dc")}
    yield {"type": "SetUiProp", "prop": "Padding", "element": text(name), "value": num(10)}


def write(name, value):
    return {"type": "SetUiProp", "prop": "Text", "element": text(name), "value": value}


def facing(eye, at):
    to = [b - a for a, b in zip(eye, at)]
    flat = math.hypot(to[0], to[2])
    return math.degrees(math.atan2(-to[0], -to[2])), math.degrees(math.atan2(to[1], flat))


def sky(make):
    make.run("set-background", color="#04030A")
    make.run("set-lighting", lighting={
        "light_direction": [-7.0, 2.2, 3.5], "light_color": "#FFE2C4", "illuminance": 5.0,
        "ambient_color": "#8A93C8", "ambient_brightness": 0.8, "shadow_map_size": 4096,
    })
    dark = {"top": "#04030A", "middle": "#090611", "bottom": "#020206", "warmth": 0.0, "brightness": 1.0}
    make.run("set-sky", sky={
        "kind": "Gradient", "lighting": False, "reflections": False, "gradient": dark,
        "stars": {"enabled": True, "density": 0.02, "brightness": 1.5, "magnitude_slope": 6.0},
    })
    # Fixed, so that whatever gets brighter on a wall really does.
    make.run("set-post-process", post={
        "exposure_ev": 3.2, "tonemapping": "ReinhardLuminance", "bloom_enabled": True, "bloom_intensity": 0.02,
    })


def world(make, art):
    make.run("import-assets", paths=[str(art / "moon.png"), str(art / "moon-bumps.png")])
    found = {Path(p).name: p for p in assets(make)}
    ball = {"shape": "Sphere", "color": "#9A6A55", "radius": RADIUS}
    ember = make.actor(
        WORLD, ball, CENTER, albedo_texture=found["moon.png"], normal_texture=found["moon-bumps.png"]
    )
    # The Great Rift: laid down as a line of points, then a branch, a pool and
    # a cold island in it.
    rift = make.run("add-glow", actorId=ember, kind="fissure", at=[-14, 92], name="Great Rift")["glow"]
    make.run("edit-glow", actorId=ember, glow=rift, change={"strokes": []})
    line = [[-44, 66], [-35, 74], [-30, 86], [-19, 83], [-12, 93], [-15, 104], [-2, 108], [6, 121]]
    make.run("paint-glow", actorId=ember, glow=rift, points=line, width=2.6, taper=0.75)
    make.run("paint-glow", actorId=ember, glow=rift, points=[[-19, 83], [-9, 76], [-5, 66]], width=1.7, taper=0.6)
    make.run("paint-glow", actorId=ember, glow=rift, points=[[-14, 94]], width=5.5)
    make.run("paint-glow", actorId=ember, glow=rift, points=[[-13.5, 95]], width=1.8, erase=True)
    make.run("edit-glow", actorId=ember, glow=rift, change={
        "at": 12, "rise": 10, "nits": 60000, "color": "#FF5A1E", "ragged": 0.55, "falloff": 0.55,
        # Crusts over fast, breaks open once more, then dies slowly.
        "cooling": [[40, 0.62], [75, 0.5], [95, 0.72], [150, 0.34], [260, 0.1], [420, 0.0]],
        "mark": {"kind": "crack", "depth": 0.9, "tint": "#120D0B", "stain": 0.85},
    })
    fields = make.run("add-glow", actorId=ember, kind="patch", at=[24, 128], name="Ash fields")["glow"]
    make.run("edit-glow", actorId=ember, glow=fields, change={"at": -60, "nits": 9000, "half_life": 240, "color": "#FF8A3C"})
    late = make.run("add-glow", actorId=ember, kind="impact", at=[-28, 118], name="Afterbreak")["glow"]
    make.run("edit-glow", actorId=ember, glow=late, change={
        "on_cue": True, "at": 90, "rise": 2, "nits": 90000, "half_life": 25, "color": "#FFC46B",
        "mark": {"kind": "crater", "depth": 0.8},
    })
    make.run("set-property", target=f"actor:{ember}/LuminousBody", path="body.period", value=TURN)

    # Nothing glows on the moonlet: it is a luminous body so that it can stand
    # in the way of one. Blocks carry it round, by the same clock.
    look = {"shape": "Sphere", "color": "#6F7480", "radius": 46.0}
    shade = make.actor(MOONLET, look, [CENTER[0], CENTER[1], CENTER[2] - 540])
    spot = {"component": "LuminousBody", "body": {"period": 0.0, "events": []}}
    make.run("add-actor-component", actorId=shade, component=spot)
    # It passes before Ashford's sky at 41 seconds, once in four minutes.
    away = [a - c for a, c in zip((0, 1.6, 0), CENTER)]
    far = math.sqrt(sum(v * v for v in away))
    unit = [v / far for v in away]
    angle = op("Mul", op("Sub", ask("glow_clock"), num(41)), num(1.5))
    at = lambda i: op(
        "Add", num(CENTER[i]), op("Mul", num(540 * unit[i]), op("Math", text("Cos"), angle))
    )
    make.strand(shade, {"type": "WhenStarted"}, {"type": "Forever", "body": [{
        "type": "GoTo",
        "x": op("Add", at(0), op("Mul", num(540), op("Math", text("Sin"), angle))),
        "y": at(1), "z": at(2),
    }]})
    return ember


def assets(make):
    def walk(node):
        if isinstance(node, dict):
            path = node.get("path")
            if isinstance(path, str):
                yield path
            for value in node.values():
                yield from walk(value)
        elif isinstance(node, list):
            for value in node:
                yield from walk(value)
    return list(walk(make.run("list-assets")))


def lamp(make, name, at, color):
    bulb = {"shape": "Sphere", "color": color, "radius": 0.12}
    make.actor(f"{name} lamp", bulb, at, emissive=color, emissive_energy=3.0)
    light = make.actor(f"{name} lamp light", {"shape": "Cuboid", "color": color, "size": [0.1] * 3}, at)
    for part in ("Look", "Render", "Material"):
        make.run("remove-actor-component", actorId=light, name=part)
    spec = {"kind": "Point", "color": color, "intensity": 220.0, "range": 11.0}
    make.run("add-actor-component", actorId=light, component={"component": "Light", "light": spec})


def town(make, name, at, lamp_color, wall):
    """An island with a hut, a white wall that faces the world and lamps of its
    own. `-z` of the town is towards the world."""
    turn, _ = facing(at, CENTER)
    sin, cos = math.sin(math.radians(turn)), math.cos(math.radians(turn))
    def put(x, y, z):
        return [at[0] + x * cos + z * sin, at[1] + y, at[2] - x * sin + z * cos]
    def box(what, color, middle, size, tip=0.0):
        make.box(f"{name} {what}", color, put(*middle), size, turn=[tip, turn, 0])
    box("ground", "#6A625C", (0, -3, 0), [48, 6, 44])
    for i, (x, z, s) in enumerate([(-16, -15, 2.4), (13, -17, 1.7), (18, 6, 2.8), (-19, 9, 3.2), (6, 17, 2.0)]):
        make.box(f"{name} rock {i + 1}", "#5B534E", put(x, s * 0.2, z), [s, s, s * 1.2], turn=[14 * i, turn + 40 * i, 9])
    # The hut, its door away from the world.
    for what, middle, size in [
        ("front", (-8, 1.5, -3), [6, 3, 0.3]), ("left", (-11, 1.5, 0), [0.3, 3, 6]),
        ("right", (-5, 1.5, 0), [0.3, 3, 6]), ("back", (-9.6, 1.5, 3), [2.8, 3, 0.3]),
        ("lintel", (-6.6, 2.75, 3), [3.4, 0.5, 0.3]), ("roof", (-8, 3.15, 0), [7, 0.3, 7]),
    ]:
        box(f"hut {what}", "#8C8175" if what != "roof" else "#453B36", middle, size)
    # Pale stone where the light lands: a terrace with stones standing on it
    # to throw shadows, and a wall turned half to the world.
    box("terrace", "#D8D4CC", (1, 0.06, 3), [7.5, 0.12, 8.5])
    for i, (x, z, high) in enumerate([(-0.9, 1.4, 1.3), (1.4, -0.2, 1.7), (3.2, 2.6, 0.9)]):
        box(f"standing stone {i + 1}", "#8D8479", (x, high / 2, z), [0.35, high, 0.35])
    make.box(f"{name} white wall", "#D8D4CC", put(7.2, 1.2, 6), [6.0, 2.4, 0.25], turn=[0, turn + 66, 0])
    for i, (x, z, high) in enumerate([(13, 8, 4.5), (15.5, 2, 3.2), (-2, 13, 3.6)]):
        box(f"house {i + 1}", wall, (x, high / 2, z), [4.2, high, 4.2])
    for i, (x, z) in enumerate([(9.5, 9), (-4.2, 7.5)]):
        box(f"post {i + 1}", "#3C3632", (x, 1.3, z), [0.12, 2.6, 0.12])
        lamp(make, f"{name} {i + 1}", put(x, 2.75, z), lamp_color)
    middle = make.actor(name, {"shape": "Cuboid", "color": "#FFFFFF", "size": [0.2] * 3}, put(0, 1.6, 0))
    make.hide(middle)
    lit = {"component": "GlowSite", "site": {"radius": 30.0, "shadows": True}}
    make.run("add-actor-component", actorId=middle, component=lit)
    return put


def camera(make, name, eye, look, fov, view):
    turn, pitch = facing(eye, look)
    # A camera's eye stands 0.6 m over its actor.
    at = [eye[0], eye[1] - 0.6, eye[2]]
    actor = make.actor(name, {"shape": "Cuboid", "color": "#4C97FF", "size": [0.3] * 3}, at, turn=[0, turn, 0])
    make.hide(actor)
    make.strand(actor, {"type": "WhenMessage", "name": view}, {"type": "AttachComponent", "component": "Camera"},
                {"type": "SetCameraView", "view": "FirstPerson"}, {"type": "SetCameraPitch", "degrees": num(pitch)},
                {"type": "SetCameraFov", "fov": num(fov)})


def hundredths(value):
    return op("Div", op("Round", op("Mul", value, num(100))), num(100))


def keeper(make):
    box = {"shape": "Cuboid", "color": "#FFFFFF", "size": [0.2] * 3}
    keeper = make.actor("Keeper", box, [0, -20, 0])
    make.hide(keeper)
    joined = None
    def line(*parts):
        nonlocal joined
        for part in parts:
            part = text(part) if isinstance(part, str) else part
            joined = part if joined is None else op("Join", joined, part)
    rift = lambda name, *more: ask(name, text("Great Rift"), text(WORLD), *map(text, more))
    line("Clock ", op("Round", ask("glow_clock")), " s, rift at ", op("Round", rift("glow_heat")), "%\n")
    for place in (ASHFORD, CINDER):
        line(f"{place}: ", op("Round", rift("glow_shows", place)), "% shows, ",
             hundredths(ask("glow_lux_outside", text(""), text(WORLD), text(place))), " lux\n")
        line("  in the way: ", rift("glow_hidden", place), "\n")
    line("On you: ", hundredths(ask("glow_lux", text(""), text(WORLD), text("Player"))), " lux")
    hint = "The ground is cracking up there.\n1 Ashford, 2 Cinder Bay, 3 orbit\nE breaks it open again\nT half a turn on, R start over"
    make.strand(keeper, {"type": "WhenStarted"}, *label("hint", "TopLeft", 16, 380, 116),
                *label("board", "TopRight", -16, 340, 150), write("hint", text(hint)),
                {"type": "Forever", "body": [write("board", joined), {"type": "Wait", "duration": num(0.1)}]})
    for key, view in (("1", "view ashford"), ("2", "view cinder"), ("3", "view orbit")):
        make.strand(keeper, {"type": "WhenKeyPressed", "key": key}, {"type": "Broadcast", "name": view})
    make.strand(keeper, {"type": "WhenKeyPressed", "key": "e"}, verb("start_glow", text("Afterbreak"), text(WORLD)))
    make.strand(keeper, {"type": "WhenKeyPressed", "key": "t"},
                verb("set_glow_clock", op("Add", ask("glow_clock"), num(TURN / 2))))
    make.strand(keeper, {"type": "WhenKeyPressed", "key": "r"}, verb("forget_glow", text("Afterbreak"), text(WORLD)),
                verb("set_glow_clock", num(0)), {"type": "Broadcast", "name": "view ashford"})
    test(make, keeper, rift)


def test(make, keeper, rift):
    """What the project promises, as a test that the Play button's menu runs."""
    expect = lambda condition, why: verb("expect", condition, text(why))
    def at(seconds):
        return verb("set_glow_clock", num(seconds)), {"type": "Wait", "duration": num(0.15)}
    hidden = lambda place, by: op("Eq", rift("glow_hidden", place), text(by))
    make.strand(
        keeper, {"type": "WhenTestRuns", "name": "The rift lights one town, then the other"}, *at(5),
        expect(hidden(ASHFORD, "not glowing"), "The rift glows before it opens"), *at(28),
        expect(hidden(ASHFORD, "nothing"), "Ashford should see the rift"),
        expect(hidden(CINDER, "its own body"), "Cinder Bay sees it through the world"), *at(41),
        expect(hidden(ASHFORD, "another body"), "The moonlet should eclipse it over Ashford"), *at(66),
        expect(hidden(CINDER, "nothing"), "Cinder Bay should see it by now"), *at(95),
        expect(hidden(ASHFORD, "its own body"), "It should have turned away from Ashford"), *at(600),
        expect(op("Gt", num(0.01), rift("glow_heat")), "It should be cold by ten minutes"),
        # A test leaves the saved clock as it would want to find it.
        *at(0), verb("pass_test"),
    )


def build(shell, out, name="Ember world"):
    """Makes the project in `out`, saves it, and answers with its folder."""
    art = Path(smoke.__file__).resolve().parents[1] / "res/samples/scar-light"
    make = Maker(shell)
    make.run("create-project", name=name, location=str(out), mode="ThreeD")
    for actor in smoke.actors(shell.run("sync-status")["state"]):
        make.run("remove-actor", actorId=actor["id"])
    sky(make)
    world(make, art)
    ashford = town(make, ASHFORD, (0, 0, 0), "#9CD3FF", "#77808A")
    bay = town(make, CINDER, BAY, "#B8FFC8", "#8A8276")
    look = {"shape": "Capsule", "color": "#4C97FF", "radius": 0.35, "height": 1.0}
    player = make.run("add-actor", shape="Capsule", name="Player")
    make.run("set-actor-visual", actorId=player, visual=look)
    start = ashford(2.5, 1.0, 11)
    turn, _ = facing(start, CENTER)
    make.run("set-actor-placement", actorId=player, placement={"position": start, "rotation": [0, turn, 0], "scale": 1.0})
    make.run("apply-player-preset", actorId=player, preset="first-person-3d", convert=True)
    make.strand(player, {"type": "WhenMessage", "name": "view ashford"}, {"type": "AttachComponent", "component": "Camera"},
                {"type": "SetCameraView", "view": "FirstPerson"}, {"type": "SetCameraFov", "fov": num(75)})
    camera(make, "Bay camera", bay(2.5, 1.9, 13), [c * 0.25 + b * 0.75 for c, b in zip(CENTER, bay(4, 1.5, 5))], 75, "view cinder")
    # Over the side between the towns, where it sees what both of them do.
    way = math.radians(57)
    eye = [CENTER[0] + 330 * math.sin(way), CENTER[1] - 60, CENTER[2] + 330 * math.cos(way)]
    camera(make, ORBIT, eye, CENTER, 55, "view orbit")
    keeper(make)
    make.run("select-actor", actorId=player)
    make.run("save-project")
    return shell.run("sync-status")["state"]["project_path"]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path, required=True, help="folder to make the project in")
    parser.add_argument("--shell", type=Path, default=Path("target/debug/blockloom-shell"))
    parser.add_argument("--name", default="Ember world")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    shell = smoke.Shell(str(args.shell.resolve()), False, dict(os.environ))
    try:
        print(build(shell, args.out.resolve(), args.name))
    finally:
        shell.close()


if __name__ == "__main__":
    main()

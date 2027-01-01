"""What both flights share: a ship to fly, what its screen says, and things at
places that are seen from afar. All of it is ordinary project authoring."""

from kit import *  # noqa: F403

TRUE = op("True")


def tenth(n, places=1):
    k = 10 ** places
    return op("Div", op("Round", op("Mul", n, k)), k)


def yes(value):
    return op("Eq", value, TRUE)


def part(game, actor, kind_, **payload):
    game.sh("add-plugin-component", actorId=actor, component=f"{PLUGIN}/{kind_}", payload=payload)


def space(game, **settings):
    """An actor in the middle that says how this space works."""
    actor = game.actor("Space", {"shape": "Sphere", "color": "#000000", "radius": 0.1}, (0, 0, 0), visible=False)
    part(game, actor, "space", **settings)
    world = lambda path, value: game.sh("set-property", target="world", path=path, value=value)
    world("background", "#000000")
    world("lighting.illuminance", 9000.0)
    world("lighting.light_color", "#FFF4E0")
    world("lighting.light_direction", [5.0, 7.5, 4.5])
    world("lighting.ambient_brightness", 900.0)
    return actor


def ship(game, at, **settings):
    """What the player flies. Nothing else moves it, so it has no body."""
    actor = game.actor("Ship", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.1, 0.2]}, at, visible=False)
    part(game, actor, "ship", **settings)
    game.sh("add-component", actorId=actor, type="Camera")
    game.sh("set-property", target=f"actor:{actor}/Camera", path="camera.view", value="FirstPerson")
    game.sh("set-property", target=f"actor:{actor}/Camera", path="camera.offset", value=[0, 0, 0])
    game.sh("set-property", target=f"actor:{actor}/Camera", path="camera.fov", value=62)
    return actor


def seen(game, name, on, at, size, color, shape="Cuboid", **more):
    """A thing at a place: an actor for up close, and what its light shows
    from far away."""
    wide, high, deep = size
    visual = {
        "Cuboid": {"shape": "Cuboid", "color": color, "size": list(size)},
        "Sphere": {"shape": "Sphere", "color": color, "radius": wide / 2},
        "Capsule": {"shape": "Capsule", "color": color, "radius": wide / 2, "height": high - wide},
    }[shape]
    actor = game.actor(name, visual, at)
    kind = "box" if shape == "Cuboid" else "ball"
    part(game, actor, "sight", on=on, shape=kind, wide=wide, high=high, deep=deep, color=color, **more)
    return actor


SCREEN = ["clock", "place clock", "doing", "numbers", "weight", "note", "why", "throttle words"]


def flight_screen(extra=(), keys=""):
    w = [card("flight", ("TopLeft", 16, 16), 340),
         words("clock", "flight", bind="clock", tall=22, wide=312),
         words("place clock", "flight", bind="place clock", tall=15, wide=312),
         words("doing", "flight", bind="doing", tall=16, color="#F2C14E", wide=312),
         words("numbers", "flight", bind="numbers", tall=14, color=SOFT, wide=312),
         words("weight", "flight", bind="weight", tall=14, color=SOFT, wide=312),
         card("notes", ("TopRight", -16, 16), 360),
         words("why", "notes", bind="why", tall=15, wide=332),
         words("note", "notes", bind="note", tall=14, color="#F2C14E", wide=332),
         *extra,
         widget("bar", "HorizontalBox", "", at=("Bottom", 0, -16),
                layout={"width": "Auto", "height": "Auto", "gap": 6, "padding": [10, 8, 10, 8]},
                paint={"background": CARD, "radius": 10})]
    return w


def document(widgets):
    return {"widgets": widgets, "theme": "Dark", "scale": "ScaleWithSize", "reference_size": [1280, 720],
            "safe_area": [0, 0, 0, 0], "version": 1}


def fly(game, actor):
    """Keys and mouse for the ship. The plugin flies it from these blocks."""
    down = lambda key: op("KeyDown", key)
    axis = lambda plus, minus: op("Sub", op("Add", 0, down(plus)), op("Add", 0, down(minus)))
    push = var("throttle")
    game.strand(actor, {"type": "WhenStarted"}, put("throttle", 0.1), put("was flying", False), forever(
        # Look with the arrows, or with the mouse while Q is held.
        do("ship_turn", op("Mul", axis("left", "right"), 1.2), op("Mul", axis("up", "down"), 1.2)),
        check(down("q"), do("ship_turn", op("Mul", op("MouseDeltaX"), -0.15), op("Mul", op("MouseDeltaY"), -0.15))),
        {"type": "SetRotation", "axis": "Y", "degrees": read("ship_yaw")},
        {"type": "SetCameraPitch", "degrees": read("ship_pitch")},
        put("ahead", axis("w", "s")), put("right", axis("d", "a")), put("up", axis("space", "shift")),
        check(op("Gt", op("Add", op("Math", "Abs", var("ahead")), op("Add", op("Math", "Abs", var("right")), op("Math", "Abs", var("up")))), 0),
              do("ship_fly", op("Mul", var("ahead"), push), op("Mul", var("right"), push), op("Mul", var("up"), push)),
              put("was flying", True),
              other=[check(yes(var("was flying")), do("ship_coast"), put("was flying", False))]),
        wait(0)))
    for key_, share in (("1", 0.02), ("2", 0.1), ("3", 0.5), ("4", 1)):
        game.strand(actor, {"type": "WhenKeyPressed", "key": key_}, put("throttle", share), column=1)
    game.strand(actor, {"type": "WhenKeyPressed", "key": "h"}, do("ship_hold"), column=1)
    game.strand(actor, {"type": "WhenKeyPressed", "key": "f"}, do("ship_coast"), column=1)
    game.strand(actor, {"type": "WhenKeyPressed", "key": "z"}, {"type": "SetCameraFov", "fov": slot(14)}, column=1)
    game.strand(actor, {"type": "WhenKeyPressed", "key": "x"}, {"type": "SetCameraFov", "fov": slot(62)}, column=1)


def readings(place):
    """What the screen says, from the plugin's own reporters."""
    light = check(yes(read("can_see", place)),
                  put("place clock", join("Light from ", place, " shows ", tenth(read("clock_in_light", place)), " s, ",
                                          tenth(read("light_age", place)), " s old")),
                  other=[put("place clock", join(place, ": ", read("light_state", place)))])
    return [
        put("clock", join("Your clock  ", tenth(read("own_clock", "")), " s")),
        light,
        put("doing", join("Ship: ", read("ship_doing"), ", throttle ", op("Mul", var("throttle"), 100), "%")),
        put("numbers", join("Speed ", tenth(op("Mul", read("ship_speed"), 100)), "% of light.  Light shift ",
                            tenth(read("light_shift", place), 2))),
    ]


def stop_gap(thrust, light):
    """How far stopping takes from this speed, by the formula for a steady
    burn in flat space."""
    v = read("ship_speed")
    stretch = op("Div", 1, op("Math", "Sqrt", op("Sub", 1, op("Mul", v, v))))
    return op("Div", op("Mul", op("Sub", stretch, 1), light * light), thrust)
